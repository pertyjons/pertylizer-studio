//! The render loop's source may not contain what the render loop may not do.
//!
//! The counting-allocator test covers allocation behaviourally. Three of the four rules
//! it cannot see: a lock, an I/O call, and a logging macro all leave the allocator alone
//! while breaking the audio thread just as thoroughly. This is a **lint-grade** check
//! over a named region of files, each of which exists as its own file so the region needs
//! no exceptions — `prepare` allocates legitimately, and a scan over one file holding
//! both could only be a scan with holes.
//!
//! # The region, and why it grew
//!
//! Phase 1's region was one file: `src/render/hot.rs`. Phase 2 dispatches through a
//! prepared function table, so the loop reaches code that is not in it — and
//! [ADR-0004](../../../docs/decisions/ADR-0004-native-node-representation.md) clause
//! 4 makes that a hard requirement rather than a preference: **every callee reachable
//! from the loop must be enumerable from source**, because the phase's real-time
//! guarantee is a source-level transitive check. A dispatch shape whose callee set could
//! not be enumerated was excluded by that clause regardless of its speed.
//!
//! So the region is the loop plus the kernels, the callee set is the registry, and
//! [`the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel`] checks that the
//! registry and the kernels agree, as far as reading the source can establish.
//! Phase 3 adds `src/schedule/hot.rs`, which selects a borrowed compiled-event span
//! before calling the renderer and is subject to the same rules.
//!
//! What this cannot do is stop someone moving code out of the region to dodge it. That is
//! true of any structural check; what it does stop is the ordinary case, where a helper
//! that locks or logs is added to the hot path without anyone noticing.

use std::path::{Path, PathBuf};

/// The files the real-time rules cover, relative to the crate root.
///
/// The three `hot.rs` files are the arbiter, scheduler and renderer loops. `kernels.rs`
/// is everything the renderer calls through the prepared function table — and the registry
/// that resolves those pointers is deliberately *not* here, because it runs at
/// admission, allocates, and reads the IR.
///
/// `src/publish/hot.rs` joined when the publication arbiter did. It runs on the audio
/// thread ahead of the renderer, so leaving it out would have left the one path that
/// *writes* renderer input unscanned while the path that reads it was covered.
///
/// `src/ingress/hot.rs` joined with the live ingress store, for the same reason and one
/// more: it is the only file in the region that **writes back** into a producer's own
/// storage while the call runs, so an allocation there would be one the producing half
/// never sees.
/// `src/host/hot.rs` adds the simulated output callback, including silence and
/// fault paths that run before entering the renderer.
/// `src/host/session/hot.rs` adds ordered transport at each new quantum boundary.
/// `ordered/admission.rs` adds fixed-slot serial admission and receipt moves used on audio.
/// `ordered/transfer/hot.rs` adds owning packet handoff around that same serial runtime.
/// ADR-0069 adds synthetic input admission, clock arithmetic and callback delegation.
/// ADR-0070 adds the borrowed terminal signal and split input/audio callback wrapper.
/// The private mixed boundary operation joins when the bound audio half first moves
/// its compiled anchor and release state together. Its live command service joins
/// with the occurrence table that resolves live handles on the audio half. The private
/// whole-owner reset joins with its boundary decision, cross-fade and discarded quantum.
/// Rehearsal counter mutations and the seed-row walk have their own checked hot file;
/// off-thread usage and storage snapshots remain outside this region.
/// Structural continuation's authored note and parameter-group lookups join with their
/// first mixed consumer; their cold preparation stays outside.
const REGION: [&str; 98] = [
    "src/articulation/hot.rs",
    "src/recording/notes/loop_capture/ordered/input/capture/transfer/hot.rs",
    "src/recording/notes/loop_capture/ordered/input/hot.rs",
    "src/recording/notes/loop_capture/ordered/input/clock.rs",
    "src/recording/notes/loop_capture/ordered/input/capture/hot.rs",
    "src/recording/notes/loop_capture/ordered/hot.rs",
    "src/recording/notes/loop_capture/ordered/transfer/hot.rs",
    "src/recording/notes/loop_capture/ordered/admission.rs",
    "src/recording/notes/loop_capture/hot.rs",
    "src/looping/journal/hot.rs",
    "src/looping/hot.rs",
    "src/stream/crossing/hot.rs",
    "src/time/timeline.rs",
    "src/time/assignments.rs",
    "src/oversampling/hot.rs",
    "src/recording/hot.rs",
    "src/recording/pcm/hot.rs",
    "src/recording/pcm/source/hot.rs",
    "src/host/session/transfer/pcm/hot.rs",
    "src/recording/notes/hot.rs",
    "src/recording/notes/session/hot.rs",
    "src/host/hot.rs",
    "src/host/session/hot.rs",
    "src/host/session/parameters_hot.rs",
    "src/host/session/transfer/hot.rs",
    "src/host/session/transfer/replacement/hot.rs",
    "src/host/session/transfer/replacement/running/hot.rs",
    "src/host/session/source/hot.rs",
    "src/render/hot.rs",
    "src/render/producer_hot.rs",
    "src/ir/producer_programs/hot.rs",
    "src/diagnostics/hot.rs",
    "src/render/migration/hot.rs",
    "src/render/continuation.rs",
    "src/render/bindings.rs",
    "src/plan/binding.rs",
    "src/plan/note_binding/hot.rs",
    "src/plan/prospective_binding/hot.rs",
    "src/controller/hot.rs",
    "src/host/mixed_targets/hot.rs",
    "src/stream/mixed/transfer/continuation/hot.rs",
    "src/host/session/transfer/replacement/continuation/hot.rs",
    "src/render/rehearsal/hot.rs",
    "src/render/slot.rs",
    "src/observe/hot.rs",
    "src/observe/transport/hot.rs",
    "src/schedule/hot.rs",
    "src/publish/hot.rs",
    "src/identity/hot.rs",
    "src/identity/groups/hot.rs",
    "src/ingress/hot.rs",
    "src/ingress/offers.rs",
    "src/ingress/release.rs",
    "src/stream/live.rs",
    "src/stream/mixed/hot.rs",
    "src/stream/mixed/occurrence/hot.rs",
    "src/stream/mixed/reset/hot.rs",
    "src/stream/mixed/reset/host/publication_hot.rs",
    "src/stream/mixed/reset/host/continuation_hot.rs",
    "src/stream/mixed/transfer/publication.rs",
    "src/stream/mixed/transfer/publication/mailbox/hot.rs",
    "src/host/mixed_input/hot.rs",
    "src/host/live/hot.rs",
    "src/host/live/parameter_hot.rs",
    "src/host/live/swap_hot.rs",
    "src/host/audio_input/hot.rs",
    "src/host/pulse/hot.rs",
    "src/node/kernels.rs",
    "src/inserts.rs",
    "src/convolution.rs",
    "src/voice/math_oscillator.rs",
    "src/voice/tract.rs",
    "src/voice/sid.rs",
    "src/voice/oscillator.rs",
    "src/voice/filter.rs",
    "src/voice/envelope.rs",
    "src/voice/glide.rs",
    "src/voice/mseg.rs",
    "src/voice/noise.rs",
    "src/voice/wavetable.rs",
    "src/output.rs",
    "src/voice/spatial.rs",
    "src/voice/choir.rs",
    "src/spectral.rs",
    "src/voice.rs",
    "src/voice/types.rs",
    "src/dsp.rs",
    "src/dsp_math.rs",
    "src/hash.rs",
    "src/sample/prepared/hot.rs",
    "src/sample/selection/hot.rs",
    "src/plan/sampler_hot.rs",
    "src/script/hot.rs",
    "src/authored/hot.rs",
    "src/tempo/hot.rs",
    "../script/src/eval.rs",
    "../script/src/bytecode.rs",
    "../script/src/hash.rs",
];

fn read_region_file(relative: &str) -> String {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The lint permits one terminal test module, never an arbitrary unscanned suffix.
fn production_before_terminal_tests(source: &str) -> &str {
    let Some((production, suffix)) = source.split_once("#[cfg(test)]") else {
        return source;
    };
    let tests = strip_comments(suffix);
    if tests.trim() == "mod tests;" {
        return production;
    }
    let body = tests
        .trim()
        .strip_prefix("mod tests {")
        .expect("one test module");
    let mut depth = 1_u32;
    for (at, character) in body.char_indices() {
        match character {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            assert!(
                body[at + 1..].trim().is_empty(),
                "production after test module"
            );
            return production;
        }
    }
    panic!("unclosed test module");
}

#[test]
fn test_module_exclusion_cannot_hide_a_production_suffix() {
    let source = "fn before() {}\n#[cfg(test)]\nmod tests { fn test() {} }";
    assert_eq!(production_before_terminal_tests(source), "fn before() {}\n");
    assert!(
        std::panic::catch_unwind(|| {
            production_before_terminal_tests(&format!(
                "{source}\nfn hidden() {{ std::fs::read(\"x\"); }}"
            ));
        })
        .is_err()
    );

    let external = "fn before() {}\n#[cfg(test)]\nmod tests;\n";
    assert_eq!(
        production_before_terminal_tests(external),
        "fn before() {}\n"
    );
    assert!(
        std::panic::catch_unwind(|| {
            production_before_terminal_tests(&format!(
                "{external}fn hidden() {{ std::fs::read(\"x\"); }}"
            ));
        })
        .is_err()
    );
}

fn scanned_vm_import(file: &str, item: &str, imported: &str) -> bool {
    SCANNED_VM_IMPORTS
        .iter()
        .any(|(importer, name, prefix, _)| {
            // Only the two explicit import shapes are accepted; nested paths and aliases
            // cannot borrow a waiver merely by sharing the final function name.
            *importer == file
                && *name == imported
                && item.strip_prefix(prefix).is_some_and(|rest| {
                    rest == imported
                        || rest
                            .strip_prefix('{')
                            .and_then(|r| r.strip_suffix('}'))
                            .is_some_and(|members| {
                                members.split(',').map(str::trim).any(|m| m == imported)
                                    && !members.contains("::")
                                    && !members.contains('{')
                                    && !members.contains(" as ")
                            })
                })
        })
}

#[test]
fn a_vm_import_waiver_requires_the_scanned_origin() {
    let file = "../script/src/eval.rs";
    assert!(scanned_vm_import(
        file,
        "crate::hash::{splitmix64, splitmix64_unit}",
        "splitmix64"
    ));
    for import in [
        "crate::other::splitmix64",
        "crate::other::{splitmix64}",
        "crate::hash::{other::splitmix64}",
        "crate::hash::{other as splitmix64}",
    ] {
        assert!(!scanned_vm_import(file, import, "splitmix64"), "{import}");
    }
}

/// Every file in the region, as (name, source).
fn region_sources() -> Vec<(&'static str, String)> {
    REGION
        .iter()
        .map(|relative| {
            let source = read_region_file(relative);
            let source = if relative.starts_with("../script/") {
                production_before_terminal_tests(&source).to_owned()
            } else {
                source
            };
            (*relative, source)
        })
        .collect()
}

fn hot_path_source() -> String {
    read_region_file("src/render/hot.rs")
}

fn scheduler_hot_path_source() -> String {
    read_region_file("src/schedule/hot.rs")
}

fn publication_hot_path_source() -> String {
    read_region_file("src/publish/hot.rs")
}

/// The file's code lines, with comments and doc comments removed.
///
/// A comment naming a forbidden construct is how the reasons get recorded — this file's
/// own header does it — so scanning them would make the check unusable.
fn code_lines(source: &str) -> Vec<(usize, String)> {
    source
        .lines()
        .enumerate()
        .map(|(index, line)| (index + 1, line.trim().to_owned()))
        .filter(|(_, line)| {
            !line.is_empty()
                && !line.starts_with("//")
                && !line.starts_with("///")
                && !line.starts_with("//!")
        })
        .collect()
}

#[test]
fn the_render_loop_takes_no_lock_and_performs_no_io_or_logging() {
    let forbidden = [
        ("Mutex", "a blocking lock"),
        ("RwLock", "a blocking lock"),
        (".lock(", "a blocking lock"),
        (".read(", "a blocking lock or an I/O read"),
        (".write(", "a blocking lock or an I/O write"),
        ("println!", "logging"),
        ("eprintln!", "logging"),
        ("dbg!", "logging"),
        ("tracing::", "logging"),
        ("log::", "logging"),
        ("std::fs", "filesystem I/O"),
        ("File::", "filesystem I/O"),
        ("std::thread", "scheduling"),
        ("std::time", "a clock read"),
    ];

    let mut found = Vec::new();
    for (file, source) in region_sources() {
        for (line_number, line) in code_lines(&source) {
            for (needle, why) in forbidden {
                if line.contains(needle) {
                    // Match the File type token, not the suffix of the VM's RegisterFile.
                    if needle == "File::"
                        && !line.match_indices(needle).any(|(at, _)| {
                            at == 0
                                || !line[..at]
                                    .chars()
                                    .next_back()
                                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
                        })
                    {
                        continue;
                    }
                    found.push(format!(
                        "{file}:{line_number} contains `{needle}` ({why}): {line}"
                    ));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "the render loop must not do these things:\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn the_render_loop_contains_no_allocating_construct() {
    let forbidden = [
        "Vec::new",
        "Vec::with_capacity",
        "vec![",
        "to_vec()",
        "String::",
        "format!(",
        "to_owned()",
        "to_string()",
        "Box::new",
        "HashMap",
        "BTreeMap",
        "collect()",
        ".sort_by_key(",
        ".sort_by(",
        ".sort(",
        ".push(",
        ".insert(",
        ".resize(",
        ".extend(",
    ];

    let mut found = Vec::new();
    for (file, source) in region_sources() {
        for (line_number, line) in code_lines(&source) {
            for needle in forbidden {
                if line.contains(needle) {
                    // The VM's Stack is a fixed [f32; MAX_STACK], checked before indexing.
                    // These receivers are never growable collections; the allocation test
                    // also arms before the VM's first evaluation.
                    if file == "../script/src/eval.rs"
                        && needle == ".push("
                        && (line.contains("stack.push(") || line.starts_with("s.push("))
                    {
                        continue;
                    }
                    found.push(format!("{file}:{line_number} contains `{needle}`: {line}"));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "the render loop must not allocate or grow a collection:\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn the_render_loop_cannot_panic_through_an_unchecked_accessor() {
    // `unwrap` and `expect` are forbidden in production code repository-wide; on the
    // audio thread a panic is worse than a wrong sample. The stable sort is banned above
    // for a different reason — `sort_by_key` allocates while `sort_unstable_by_key` does
    // not — and this is where the panicking accessors are caught.
    let forbidden = [
        "unwrap()",
        "unwrap_or_else(",
        "expect(",
        "panic!",
        "unreachable!",
        "assert",
    ];

    let mut found = Vec::new();
    for (file, source) in region_sources() {
        for (line_number, line) in code_lines(&source) {
            for needle in forbidden {
                if line.contains(needle) {
                    found.push(format!("{file}:{line_number} contains `{needle}`: {line}"));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "the render loop must not be able to panic:\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn the_check_is_reading_the_file_it_thinks_it_is() {
    // A scan over an empty or renamed file passes every assertion above. This is the
    // control: the file has to be the render loop.
    let source = hot_path_source();
    assert!(source.len() > 2_000, "hot.rs is unexpectedly small");
    for expected in [
        "impl Renderer for PreparedRenderer",
        "fn render_quantum",
        "fn resolve_events",
        "sort_unstable_by_key",
    ] {
        assert!(
            source.contains(expected),
            "hot.rs does not contain `{expected}`; the render loop moved and this check is now \
             scanning the wrong thing"
        );
    }

    let publication = publication_hot_path_source();
    assert!(
        publication.len() > 1_000,
        "publish/hot.rs is unexpectedly small"
    );
    // The arbiter is the one path that *writes* renderer input, so a scan that quietly
    // stopped covering it would leave the write side unguarded while the read side stayed
    // green. Each name is load-bearing: `charge` is where the share is enforced, `seal`
    // is what makes the batch immutable, and `row_of` is what derives the destination from
    // the event rather than taking it from the caller.
    for expected in [
        "impl<'a> Publication<'a>",
        "pub fn charge",
        "pub fn seal",
        "fn row_of",
    ] {
        assert!(
            publication.contains(expected),
            "publish/hot.rs does not contain `{expected}`; the publication path moved and this \
             check is now scanning the wrong thing"
        );
    }

    let identity = read_region_file("src/identity/hot.rs");
    assert!(
        identity.len() > 500,
        "identity/hot.rs is unexpectedly small"
    );
    // Resolving and releasing run on the audio thread when a note edge is applied; minting
    // stays in `table.rs`, off it. The split is what lets this file be scanned at all — the
    // region is file-granular and `table.rs` allocates in its constructor.
    for expected in ["pub fn resolve", "pub fn release", "pub fn note_of"] {
        assert!(
            identity.contains(expected),
            "identity/hot.rs does not contain `{expected}`; the resolving path moved and this \
             check is now scanning the wrong thing"
        );
    }

    let slot = read_region_file("src/render/slot.rs");
    assert!(slot.len() > 1_000, "render/slot.rs is unexpectedly small");
    // The slot is where a law is applied and where a write is composed; if either moved,
    // the composition scan below would be reading a file that composes nothing.
    for expected in [
        "impl SlotState",
        "fn write_override",
        "fn resolve(self, base: ParameterValue",
    ] {
        assert!(
            slot.contains(expected),
            "render/slot.rs does not contain `{expected}`; the parameter slot moved and this              check is now scanning the wrong thing"
        );
    }

    let rehearsal = read_region_file("src/render/rehearsal/hot.rs");
    for expected in [
        "fn increment",
        "fn begin_controls",
        "fn require_total",
        "fn require_control",
        "fn wrote_control",
        "fn reject_control",
        "fn payloads",
        "fn seeded_rows",
        "fn adoption_gates",
        "fn observe_rehearsal_seeds",
        "for slot in &self.parameter_slots",
    ] {
        assert!(
            rehearsal.contains(expected),
            "the checked rehearsal counter/seed path moved: {expected}"
        );
    }

    let scheduler = scheduler_hot_path_source();
    assert!(
        scheduler.len() > 1_000,
        "schedule/hot.rs is unexpectedly small"
    );
    for expected in [
        "impl CompiledEventScheduler",
        "pub fn render",
        "quanta_needed_for",
    ] {
        assert!(
            scheduler.contains(expected),
            "schedule/hot.rs does not contain `{expected}`; the scheduler hot path moved and \
             this check is now scanning the wrong thing"
        );
    }
}

#[test]
fn the_render_loop_makes_no_topology_or_naming_decision() {
    // The Phase 2 gate adds four constructs to the three Phase 1 checked: no port
    // strings, no map lookups, no graph traversal or topology decision, no buffer
    // resizing. `HashMap` and `.resize(` are already banned by the allocation check
    // above, so these are the rest — the identities the compiler is supposed to have
    // turned into slots, and the searches it is supposed to have made unnecessary.
    let forbidden = [
        (
            "PortId",
            "a port identity is a naming decision the compiler owed",
        ),
        ("PortName", "a port string"),
        (
            "NodeId",
            "an identity that should have been compiled to a slot",
        ),
        (
            "ParameterId",
            "an identity that should have been compiled to a slot",
        ),
        ("GraphIr", "graph traversal"),
        ("IrNodeKind", "a topology decision"),
        ("IrEdge", "graph traversal"),
        (
            ".range(",
            "an ordered search where preparation owed an index",
        ),
        (
            ".find(",
            "a search where the compiler could have produced an index",
        ),
        (
            ".iter().position(",
            "a search where the compiler could have produced an index",
        ),
    ];

    let mut found = Vec::new();
    for (file, source) in region_sources() {
        for (line_number, line) in code_lines(&source) {
            for (needle, why) in forbidden {
                if line.contains(needle) {
                    found.push(format!(
                        "{file}:{line_number} contains `{needle}` ({why}): {line}"
                    ));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "the render loop must decide nothing about topology or naming:\n  {}",
        found.join("\n  ")
    );
}

#[test]
fn every_call_the_render_loop_makes_is_inside_the_checked_region() {
    // What the scans above cannot do on their own: someone moves a locking helper into
    // another file and calls it from here, and every check still passes. The file's own
    // header said exactly that. This closes it.
    //
    // Every call in this file — method, associated function, or free function, on any
    // receiver, however the line breaks fall — must match either something defined in
    // this file or a name on the allowlist below. The allowlist is not a convenience:
    // each group is justified, and a name that is not on it fails this test until
    // someone justifies it here.
    //
    // **What this cannot do, stated rather than implied.** It matches *names*, not
    // resolved targets: a helper elsewhere called `get` on some other receiver would
    // pass. Closing that needs type resolution, which a source scan does not have. Two
    // things bound the gap. The import check below means a free function cannot be
    // brought in at all, so an escape has to be a method on a type this file already
    // touches. And the counting-allocator test covers the allocation half behaviourally
    // whatever the call is named. What is left is a locking or blocking method on an
    // existing receiver, deliberately named like an accessor — and the allowlist is
    // short enough that a reader checking it would notice.
    let region: Vec<(&str, String)> = region_sources()
        .into_iter()
        .map(|(file, source)| (file, strip_comments(&source)))
        .collect();
    let source: String = region
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    // The private mixed audio path publishes terminal command-order and
    // result-push faults. The reset pair also halts its active owner and the
    // secondary owner on a terminal callback fault. An installed continuation
    // also publishes a terminal post-install fault. Keep these `store`
    // exceptions tied to the exact Release atomic writes.
    assert_eq!(
        source
            .matches("self.ingress_halt.store(true, Ordering::Release);")
            .count(),
        3
    );
    for receiver in ["self.active", "successor", "old"] {
        assert_eq!(
            source
                .matches(&format!(
                    "{receiver}.ingress_halt.store(true, Ordering::Release);"
                ))
                .count(),
            1
        );
    }
    assert_eq!(source.matches("seal.reset_seal_state(").count(), 1);
    assert_eq!(source.matches("seal.reset_seal_decide(").count(), 1);
    assert_eq!(source.matches("seal.reset_seal_decline(").count(), 1);

    let defined: Vec<String> = source
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            trimmed
                .strip_prefix("fn ")
                .or_else(|| trimmed.strip_prefix("pub fn "))
                .or_else(|| trimmed.strip_prefix("pub const fn "))
                .or_else(|| trimmed.strip_prefix("const fn "))
                .or_else(|| trimmed.strip_prefix("pub(crate) fn "))
                .or_else(|| trimmed.strip_prefix("pub(super) fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::stream::mixed) fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::host) fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::identity) fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::identity) const fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::recording::pcm) fn "))
                .or_else(|| trimmed.strip_prefix("pub(in crate::recording::pcm) const fn "))
                .or_else(|| trimmed.strip_prefix("pub(crate) const fn "))
                .or_else(|| trimmed.strip_prefix("pub(super) const fn "))
        })
        .filter_map(|rest| rest.split(['(', '<']).next())
        .map(|name| name.trim().to_owned())
        .collect();

    // Control flow, visibility and attributes, none of which are calls. `pub(crate)`,
    // `#[derive(..)]` and `#[cfg(..)]` are each an identifier followed by a parenthesis and
    // are neither reachable code nor nameable as a function. `cfg` is here because the slot
    // module compiles its modulation seam for tests only, until Phase 7 gives it a caller.
    // `not` is the `cfg` predicate in the private mixed ingress accounting branch.
    let syntax = [
        "if", "while", "for", "match", "return", "loop", "else", "fn", "let", "move", "pub",
        "derive", "cfg", "not", "allow",
    ];

    // `std` on slices, `Option`, iterators and primitives: bounds-checked accessors,
    // fills, a memmove, saturating integer arithmetic, and the one in-place sort. None
    // allocates, locks, or can panic — `get`/`get_mut` return `Option` precisely so the
    // loop indexes without panicking, and `sort_unstable_by_key` is the non-allocating
    // sort where `sort_by_key` would allocate.
    let std_calls = [
        // Spectral transforms walk admitted power-of-two planes. Slice offsets,
        // FFT stage widths and swaps are bounded by the selected transform size.
        // Array construction fills fixed-size stack records.
        "count_ones",
        "from_fn",
        "split_at_mut",
        "chunks_exact_mut",
        "try_into",
        "chunks_exact",
        "split_at",
        "trailing_zeros",
        "reverse_bits",
        "swap",
        "hypot",
        "sin_cos",
        "powi",
        // ADR-0070's prepared AtomicU8 terminal signal: a load and one bounded
        // exchange, no reset, allocation, lock or retry loop. The one Release
        // `AtomicBool::store` above publishes private mixed terminal faults.
        // Arc is only borrowed.
        "load",
        "compare_exchange",
        "store",
        // VM scalar math and bounded iterator traversal; no allocator or fallible index.
        "any",
        "rev",
        "wrapping_add",
        "wrapping_mul",
        "is_nan",
        // Primitive bit reinterpretation for explicit signed-zero extrema.
        "from_bits",
        "to_bits",
        "ceil",
        "trunc",
        "sqrt",
        "exp",
        "ln",
        "cos",
        "atan",
        "atan2",
        "tanh",
        // Immutable script table/range accessors and identity mixing through the scanned
        // splitmix64. f is the VM binop's closed inline arithmetic closure, called only
        // from run's opcode arms.
        "prepared_scripts",
        "minimum",
        "maximum",
        "for_voice",
        // The private stereo_insert_frames helper statically dispatches four
        // inline closures. Each body is in the scanned kernels.rs region.
        // Local table interpolation closure, fixed scalar conversions and compiled input flag.
        "lookup",
        "reads_host_input",
        "to_le_bytes",
        "copysign",
        "is_infinite",
        "render_wet_frame",
        "f",
        "get",
        "get_mut",
        // `Result::is_ok` and `Result::is_err`: a discriminant read on a value the caller
        // owns. Clause 4's split path uses them to sequence its two sub-calls and to decide
        // whether the callback must be silenced whole, without moving the outcome it
        // returns. Neither allocates, locks or can panic.
        "is_ok",
        "is_err",
        // `core::mem::take` and `core::mem::swap`: moves between values the caller already
        // owns. ADR-0050 clause 3's adoption exchanges the candidate's vectors with the
        // scheduler's live ones rather than building a second value, which is what keeps the
        // audio thread from allocating a retired container. Neither call touches the
        // allocator, and the counting-allocator test covers that behaviourally.
        // `Option::take`: a move out plus a `None` write, on storage the caller already
        // holds. It is how the live-note registry's scoped mass release ends a note without
        // reading the slot twice, and it neither allocates nor can panic.
        "take",
        "fill",
        "len",
        "is_empty",
        // Primitive remainder test; the quantum divisor is nonzero.
        "is_multiple_of",
        "copied",
        "copy_within",
        "copy_from_slice",
        "iter",
        // Fixed preallocated Option-entry arrays: flatten is a stack iterator
        // skipping None slots, bounded by the backing slice, without allocation.
        "flatten",
        "enumerate",
        "contains",
        "sort_unstable_by_key",
        "unwrap_or",
        "map_or",
        "ok",
        "is_some_and",
        // Borrowed Arc allocation identity: pointer comparison only, without cloning,
        // modifying reference counts, allocating, destroying or blocking.
        "ptr_eq",
        // Option discriminant plus an inline predicate; the predicate body is scanned.
        "is_none_or",
        // The live boundary's counters and the report they reach. `diagnostics_mut` hands
        // back a `&mut` to a field of the renderer; `mirror_ingress_boundary` writes four
        // `u64`s into it; and `dropped_slot`, `dropped_hold`, `dropped_identity`,
        // `orphan_releases` and `beyond_horizon` read five `u64`s out of a `Copy` struct.
        // `HOST-INV-009` requires the counts to reach the structured report, and the drain is
        // the only point at which the producing and rendering halves meet — so this crossing
        // is contractual rather than convenient. `beyond_horizon` joined when `HOST-INV-013`'s
        // single evaluation moved to the ingress boundary, which is the same crossing for the
        // same reason. None of the seven allocates, locks or can panic, and the
        // counting-allocator test covers the drain behaviourally.
        "diagnostics_mut",
        "mirror_ingress_boundary",
        "dropped_slot",
        "dropped_hold",
        "dropped_identity",
        "orphan_releases",
        "beyond_horizon",
        // `Option::is_some` and `Option::as_deref_mut`: a discriminant read, and a
        // reborrow of a `&mut` the caller already holds. The second is what lets one
        // optional ingress store be drained by **both** halves of a split render call —
        // moving the reference instead would serve only the first half, which is a
        // correctness bug rather than a real-time one, but neither call reaches the
        // allocator either way.
        "is_some",
        // Option reference projections in the capture session lane borrow fixed
        // storage; they perform no ownership transfer or allocator operation.
        "as_ref",
        "as_mut",
        "as_deref_mut",
        // `Option::as_deref`: the shared-reference twin, used to read the ingress store's
        // identity for the latch before the store is moved into the drain. A discriminant
        // read and a reborrow; it reaches no allocator.
        "as_deref",
        // `PerformanceIngress::adopted_by`: an `Option<StreamEpoch>` copied out of the
        // store. It is what lets the drain read the **one** adoption mark the off-thread
        // half set, instead of keeping a second latch that could disagree with it. A field
        // read; it reaches no allocator.
        "adopted_by",
        "try_from",
        "from",
        "ok_or",
        "map_err",
        "default",
        "checked_sub",
        "saturating_mul",
        "saturating_add",
        "saturating_sub",
        "div_ceil",
        "min",
        "max",
        "abs",
        // The parameter slot's two exponential laws (`SOUND-INV-023`): `f32::exp2` for the
        // semitone law and `f32::powf` for the decibel law. Both are pure libm calls on a
        // value the slot owns — no allocation, no lock, and no panic: an overflow is an
        // infinity, which `ParameterValue::saturating` then holds to the finite domain.
        // They run per **write**, not per frame; `SOUND-INV-024`'s per-frame advance is an
        // add, and lands in the same file under the same scan.
        "exp2",
        "powf",
        // Compressor detector dB conversion: pure f32 libm, with a positive floor.
        "log10",
        // f32::signum is a pure sign operation used by the terminating soft knee.
        "signum",
        // `CompiledPlan::taps` and `BufferRegion::end`: a slice borrow of a table the plan
        // owns and a `const fn` add of a region's offset and length. `HOST-INV-023`'s push
        // reads the tapped regions through them after the schedule walk; neither allocates,
        // locks nor can panic.
        "taps",
        "end",
        // `ParameterValue::from_frequency` and `from_amplitude`: `const fn` widenings of a
        // finite newtype into the control-write value, used by `authored_value` in the
        // kernel file — an admission-time read of a prepared record, in the region because
        // the record's variants are matched there. Neither allocates, locks nor panics.
        "from_frequency",
        "from_amplitude",
        "from_gain",
        // `Option::or` and `slice::last`: a select between two options and a bounds-checked
        // accessor returning `Option`. `SOUND-INV-024`'s per-frame read holds the segment's
        // last value for a frame past its buffer — a length only a test harness asks for —
        // rather than indexing past it.
        "or",
        "last",
        // `f32::clamp`, in the slot's two additive laws and the level's domain hold. It can
        // panic only on an inverted or `NaN` range, so the composition scan below holds
        // every `clamp` in the region to two literal bounds — the same argument the
        // `saturating` entry makes for the one clamp that lives outside the region.
        "clamp",
        // `ModulationLaw::identity`: a `const fn` match over the law enum returning the sum an
        // unmodulated slot holds. Read once, when a slot is prepared, and it neither
        // allocates, locks nor panics.
        "identity",
        // `perty_core::Velocity::saturating` (in `crates/core/src/midi.rs`) is
        // the documented policy holding a parameter-written velocity inside `[0, 1]`, which
        // is the destination's domain — `SOUND-INV-021` puts the *refusing* constructor on
        // the note payload, and the parameter path has only this one. Its body performs
        // explicit `is_nan()`, `< 0.0`, and `> 1.0` scalar comparisons with no `clamp` panic
        // branch, allocating nothing, locking nothing, and preserving `-0.0` for in-range
        // values. It lives on the shared unit type rather than at the assignment because
        // `AGENTS.md` requires a documented saturating **type** to own a policy like this.
        "saturating",
        // `SOUND-INV-021`'s expansion, both halves of it. `CompiledPlan::note_magnitudes_of`
        // is a plan-identity comparison and one checked slice of a table the plan owns;
        // `CompiledPlan::magnitude_value` checks plan/node/control ownership, then uses
        // bounded array access and scalar conversions/range comparisons. A key resolves
        // through a prepared tuning table rather than a frequency formula. Neither allocates,
        // locks, or panics: every lookup is `get`, and an out-of-range slot yields the empty slice or `None` rather than a substituted
        // frequency. They live on the plan rather than in the loop because the plan is what
        // owns the tables, and a copy of them in `hot.rs` would be a second authority on
        // where a note's magnitudes land.
        "note_magnitudes_of",
        "magnitude_value",
        // ADR-0026: the plan's prepared-sample table, read once per kernel bind through
        // one slice borrow; a playback/loop region's `start`/`crossfade` and a sample frame's
        // `as_index`, all `const fn` field reads on `Copy` newtypes in `sample.rs`; and the
        // outside-zone counter, a saturating add on the renderer's own report as the
        // orphan counters above are.
        "prepared_samples",
        "start",
        "crossfade",
        "as_index",
        "count_note_outside_zone",
        "floor",
        "sin",
        // `P07-S002`: the filter re-derives its coefficients where its corner or quality
        // moves — `f64::tan` and `f32::is_normal`, both pure — and the envelope converts a
        // duration to frames where a segment starts, with `f64::round`. None allocates,
        // locks or panics.
        "tan",
        "is_normal",
        "round",
        // `Iterator::all` over a three-element array of coefficients, in the representability
        // check the kernel shares with preparation: three comparisons, no allocation.
        "all",
        // `f64::is_finite` is one exponent comparison and compiles to a bit test. The
        // sawtooth's band-limiting residual uses it to refuse a step it cannot place in its
        // domain, which is the alternative to a negated partial-order comparison that reads
        // as a trap. It allocates nothing, locks nothing, and cannot panic.
        "is_finite",
        "matches",
        // The arbiter's half. `measured` is `EventCount`'s observation constructor — a
        // `const fn` wrapping a `u32`, which is exactly the newtype the critical rule asks
        // for in place of a bare count, and it allocates nothing. It appears in the hot
        // path because a fault and an occupancy both carry their unit rather than a raw
        // integer.
        "measured",
        // `ProducerId::as_u16` is a `const fn` field read, used to index a producer's range
        // when a scoped mass release picks its span. It allocates nothing and locks nothing.
        "as_u16",
        // The kernels' half: in-place iteration over preallocated slices, the borrow
        // split that turns slots into slices, and one sort over a fixed-size array of
        // three entries. `split_at_mut_checked` returns `Option` rather than panicking,
        // and `sort_unstable` is the non-allocating sort.
        "iter_mut",
        "zip",
        "flatten",
        "first",
        "checked_mul",
        // `u8::abs_diff` is a `const fn` integer primitive subtraction with no allocation or panic.
        "abs_diff",
        "split_at_mut_checked",
        "sort_unstable",
        "size_of",
        // `Option::map` over a `Copy` payload, in the three helpers that turn an event
        // payload into the node, control and value a sample-positioned change moves.
        "map",
        // `f32::rem_euclid`, in the delay's two-tap read (`SOUND-INV-033`): V1's own wrap of
        // a read position into its line, one remainder and one conditional add on values
        // the kernel owns. It allocates nothing, locks nothing and cannot panic — a zero
        // divisor is a `NaN`, and the line's length is checked non-empty before the read.
        // Scalar floating-point intrinsics for oscillator phase and pitch measurement.
        "log2",
        "acos",
        "fract",
        "rem_euclid",
        // `Option::and_then` in the two helpers that resolve a note edge's node and control.
        // A note-off carries only an occurrence, so resolving it is itself fallible, and the
        // slot lookup that follows is fallible too — chaining is what keeps both bounds
        // checks rather than indexing past one. The closure is a slice `get`.
        "and_then",
        // `ringbuf`'s single-producer single-consumer `try_pop` and `try_push`, in the
        // private mixed owner's live command service. Both rings are allocated with their
        // fixed capacity at arm, off-thread; each call moves one owned value through
        // that storage and one atomic index, and returns `None` or the rejected value
        // rather than waiting, growing or panicking. The service's allocation test covers
        // them behaviourally.
        "try_pop",
        "try_push",
    ];

    // This crate's own `const fn` accessors and `Copy` constructors: field reads on the
    // prepared plan, the anchor, the clock, the event envelope, and the diagnostics
    // counters, plus `new` on the checked time and count newtypes. Each is a field read
    // or a saturating add.
    let crate_accessors = [
        // FftSizeOption::size is an exhaustive four-value match. Milliseconds::to_samples
        // multiplies by the stream rate and rounds to an integer sample count.
        "size",
        "to_samples",
        // The private mixed owner returns bend credits through an Arc<AtomicUsize>:
        // `give_back` performs one Release fetch_add and no allocation or lock.
        // `written` walks at most eight prepared Option cells without allocation.
        "give_back",
        "written",
        // MixedResetSeal::reset_seal_state reads three atomics and checked Copy IDs;
        // the exact call site above keeps this exception local to reset admission.
        "reset_seal_state",
        // MixedResetSeal::reset_seal_decide is audio's one decision at `B`: an Acquire
        // load of the phase, a Relaxed load of the sealed successor and one AcqRel
        // `compare_exchange` on the phase, with no retry loop. reset_seal_decline is one Release store
        // of that phase. Neither allocates, locks or can panic; the exact call sites
        // above keep both local to the reset boundary.
        "reset_seal_decide",
        "reset_seal_decline",
        // HostProfile::capabilities is a Copy field read. AudioBlockMut::samples_mut
        // borrows its already validated, bounded sample slice without allocation.
        "capabilities",
        // PerformanceIngress::holds_outstanding reads its Copy reservation count.
        "holds_outstanding",
        "samples_mut",
        // SessionCommandId::serial is a Copy field read used by owning packet admission.
        "serial",
        // Renderer table_id delegates to LiveNotes::id, a Copy field read.
        "table_id",
        "new",
        // ADR-0050's adoption path, all `const fn` field reads or saturating counters.
        //
        // `carry_frames` is how clause 4 finds where a crossing host block is cut, and
        // `split_at_frame` is the cut itself — one `split_at_mut` over the caller's own
        // buffer, describing the same samples as two spans rather than copying them.
        // `requested` is the candidate's immutable stamp. `count_late_activation` is a
        // saturating add on the diagnostics report, exactly like the counters already here.
        "carry_frames",
        // The private mixed owner reads checked timing and the boundary
        // operation's Copy return. These const accessors only return fields.
        // Its effective-event get/shifted methods live in the scanned mixed/hot.rs.
        "effective",
        "shift",
        "retired_anchor",
        "released",
        "split_at_frame",
        "requested",
        "count_late_activation",
        // `count_displacement_fault` is the same saturating add on the diagnostics report,
        // on the terminal path an activation displacement takes. It exists apart from the
        // publication counter so the two terminal conditions stay attributable.
        "count_displacement_fault",
        // `reborrow` and `silence` are the other half of clause 4's split. A crossing block
        // is handed to two renderer calls, and the terminal contract is silence over the
        // **complete** callback rather than over the span a fault happened in — so the split
        // path has to keep both halves after lending them. `reborrow` is a shorter borrow of
        // a slice the caller already holds; `silence` is one `fill(0.0)` over it. Neither
        // allocates, locks or can panic, and the block was shape-checked at construction.
        "reborrow",
        // The local `source_error` closure constructs an enum from two Copy fields.
        "source_error",
        // Lazy Option/Iterator adapters over bounded slices; no collection or allocation.
        "ok_or_else",
        "filter_map",
        // Stack-only iterator adapters over the two admitted live owners' outcome cells.
        // The mapper is LiveInputStream::outcomes, a bounded Option/entry projection.
        "chain",
        "flat_map",
        // Bounded iterator cardinality; does not collect or allocate.
        "count",
        // Prepared plan policy and producer ID are Copy field reads. The exclusive
        // live offer selects its policy by walking immutable, admission-bounded grants.
        "stealing",
        "producer",
        "stealing_for_producer",
        // Mixed phrase recall walks the preallocated occurrence cells. These
        // iterator reductions return one copied identity or held key.
        "max_by_key",
        "find_map",
        // Local FnOnce in finish_steal; callers replace an identity in the fixed minter.
        "replace_victim_identity",
        // StealingPolicy Copy variant/field reads and Midi1Input's validated enum read.
        "steals",
        "fade",
        "event",
        // Local fixed-storage eligibility and ordering closures, whose bodies are scanned.
        "eligible",
        "order",
        // StreamControl field borrows, now owned exclusively by the authored render path.
        "anchor",
        "minter_mut",
        // PublicationArbiter reads a fixed six-entry ledger at a ProducerClass index.
        "high_water",
        // StreamAnchor::locate is checked integer subtraction/addition over Copy newtypes.
        "locate",
        "silence",
        // `charge_operation` is ADR-0046 clause 6's bounded mass release charged as **one**
        // unit of the session share. It is defined in `publish/hot.rs`, inside the scanned
        // region, and does the same index-checked ledger arithmetic `charge` does without
        // writing an event into the batch.
        "charge_operation",
        // `release_all` is the registry's scoped mass release: a bounded walk over one
        // producer's span, clearing slots and reporting their nodes into storage the
        // candidate carries. It grows nothing and its bound is checked before it writes.
        "release_all",
        // Exclusive crossing gates: the opaque scope readers match a Copy enum,
        // exclusive_gate constructs its zero-only Copy variant. Span::checked uses
        // len > 0, checked_add and a bounded comparison, returning a Copy span.
        // Gate/trigger traversal itself is scanned in stream/crossing/hot.rs.
        "crossing_note",
        "is_exclusive_gate",
        "exclusive_gate",
        "checked",
        "note_targets",
        // CompiledPlan reads the immutable grouped_voice_policy boolean for a prepass mark.
        "has_voice_group_policy",
        // CompiledPlan::compiled_note_producer is a const read of the admitted
        // Option<ProducerId>, with no traversal, allocation or identity minting.
        "compiled_note_producer",
        "channel_layout",
        "forward_event_horizon",
        "max_events_per_quantum",
        "maximum_block_size",
        "ops",
        // ADR-0041 clause 2: the plan **records** where each slot's samples live, so the
        // loop reads a region's offset and length where it used to multiply a slot index
        // by the quantum. Clause 4 adds the other two: a step carries the layout of the
        // signal it writes, and the binding hands the kernel its channel count. All are
        // field reads on `Copy` types.
        // CompiledPlan::sampler_map_resources borrows its boxed table with the plan owner;
        // construction and all resolution/zone reads are scanned in sample/prepared/hot.rs.
        // It performs no traversal, allocation, reference-count operation or mutable access.
        "sampler_map_resources",
        "regions",
        "region",
        "offset",
        "length",
        // Two precomputed buffer slots, copied from an immutable scheduled step.
        "auxiliary",
        "out_layout",
        "channels",
        "parameter_targets",
        // The bound mixed partition is immutable and prepared off-thread. These two
        // accessors borrow sorted slices; the binary search reads at most log2(groups)
        // entries and neither allocates nor locks. `instances` and `controller` are
        // Copy field reads on the checked group/span and scoped payload.
        "restoration_groups",
        "compiled_rows",
        "binary_search_by_key",
        // Binary search over the immutable tempo segments with a scalar predicate.
        "partition_point",
        // The mixed boundary preflight reads the prepared compiled producer and its
        // checked identity span. `indices` builds a stack-only Range, and the search
        // reads the already sorted compiled-row slice without allocation or locking.
        // A foreign row returns an error before the sounding registry is mutated.
        "compiled_producer",
        "spans",
        "indices",
        "binary_search",
        "instances",
        "controller",
        // `CompiledPlan::parameter_row_for_identity` centralizes the note-instance row
        // calculation shared by admission and rendering. It reads two immutable plan
        // rows with `get`, checks the voice index and uses checked addition. It allocates,
        // locks and performs I/O nowhere; an invalid group or index returns `None`.
        "parameter_row_for_identity",
        "sample_rate",
        "id",
        // `NoteIdentity::table` is a `const fn` field read. The renderer compares it against
        // its own table's id to reject a foreign occurrence, the same shape the foreign-slot
        // check already had — a comparison, not a lookup, so a stale identity from another
        // plan never indexes anything.
        "table",
        // The live-note registry's three: `admit` writes one preallocated slot, `note_of`
        // reads one, and `release` clears one. All three are indexed writes into storage
        // preparation sized to the whole admitted partition, so none can grow and none can
        // fail for want of room.
        "admit",
        "note_of",
        "release",
        "plan",
        "index",
        // `bool::then_some` is a `const fn` on a `Copy` bool that wraps an already-computed
        // value in `Option`; `voice_row` uses it to refuse a note whose identity index
        // lies past the node's instance rows, so a bad index selects nothing rather than a
        // neighbour's row. No allocation, no call beyond the branch.
        "then_some",
        // ADR-0058's steal expansion and grouped crossing-restore checks. `sum_groups`,
        // `instance_groups`, `group_instance_node`, and `is_first_physical_instance` are
        // `CompiledPlan` slice reads of tables lowering built — the first step of each
        // instance group plus O(1) owner/local lookup via `voice_identity_map`
        // (`SOUND-INV-025`) — indexed by position with `.get()` and checked addition,
        // allocating and locking nowhere.
        // `from_frames` and `as_frames` carry a fade length through a `ParameterValue`: a
        // clamp and a cast each way, no allocation and no branch beyond the clamp.
        "sum_groups",
        "instance_groups",
        "group_instance_node",
        "is_first_physical_instance",
        "from_frames",
        "as_frames",
        // `voice_instances` is a `const fn` field read on the plan — the partition's size —
        // that `steal_instance` bounds a fade's or reset's index by, the same shape as
        // `voice_row`'s `instances` read. `Option::is_none` is a `const fn` on a `Copy`
        // `Option<NoteSlot>`: the registry's answer to a fade's release, read to count an
        // orphan and never to branch into work.
        "voice_instances",
        "is_none",
        // `SOUND-INV-027`'s modulation step, three `const fn` field reads on a `Copy` step
        // the plan carries — the row a contribution lands on, the edge's depth, and the
        // count of leading operations the pre-pass runs — beside `source` and `last`, which
        // the lists above already carry for other readers. None allocates, locks or panics.
        "row",
        "depth",
        "prepass_ops",
        // The live drain's deferred starts (ADR-0058 at the boundary). `released_after_steal`
        // is one more `const fn` counter read mirrored into the report beside the others;
        // `stamp` is a local closure in `publish_pending` that builds a `TimedEvent` from two
        // `const fn` constructors — no allocation, no branch, called per deferred start.
        "released_after_steal",
        "stamp",
        // `ModulationSum::from_bend` is a `const fn` unit conversion, cents to semitones, on a
        // bounded finite `Cents`: one division, for `SOUND-INV-021`'s per-note bend.
        "from_bend",
        // One more `const fn` counter read the drain mirrors into the report.
        "orphan_expressions",
        // `ParameterValue::from_level` is a `const fn` newtype conversion, read by
        // `authored_value` for a sensitivity's prepared base (ADR-0059).
        "from_level",
        // `ParameterValue::from_bipolar` is the same shape of `const fn` newtype conversion,
        // read by `authored_value` for a mix channel's authored pan (`SOUND-INV-031`).
        "from_bipolar",
        // `PerformanceIngress::envelope_for` is a `const fn` building an `EventEnvelope` from
        // the store's epoch and a time — the one site that writes the simulated source —
        // called by the drain's `stamp` closure for each deferred start.
        "envelope_for",
        "position",
        "time",
        // Phase 3's compiled scheduler reads the renderer's current quantum boundary
        // before selecting the immutable event slice for the call.
        "clock",
        "epoch",
        "envelope",
        "payload",
        "source",
        // `ModulationStep::source_ref` and `CompiledPlan::delayed_modulation_voices`:
        // `const fn` / slice field accessors on `CompiledPlan` for Stage 8 delayed and
        // parameter-source modulations; neither allocates, locks, nor panics.
        "source_ref",
        "delayed_modulation_voices",
        "is_ingress",
        "is_negative",
        "difference",
        "checked_add",
        "checked_advance_quantum",
        "quantum_index",
        // SampleFrame::as_u32 is a const Copy field read, preserving its checked
        // u32 frame domain before the sampler's exact conversion to binary64.
        "as_u32",
        "as_u64",
        "as_i64",
        "as_f32",
        // `perty_core::Bpm::as_f64` is a `const fn` Copy field read in `tempo/hot.rs`.
        "as_f64",
        "as_usize",
        "as_slice",
        "into_frequency",
        "into_amplitude",
        "frames",
        "layout",
        "needs_reprepare",
        "set_needs_reprepare",
        "count_late_event",
        "count_stale_epoch_event",
        "count_out_of_horizon_event",
        "count_arrival_stamped_event",
        "count_foreign_slot_event",
        "count_orphan_note_event",
        "count_oversized_callback",
        "count_publication_fault",
        // DiagnosticsReport performs one saturating counter increment.
        "count_authored_source_fault",
        // `PreparedRenderer::diagnostics` and `DiagnosticsReport::needs_reprepare` are
        // `const fn` field reads. The scheduler consults them before publishing so a dead
        // epoch is not faulted a second time, which is a read of state the loop already
        // owns rather than new work.
        "diagnostics",
        "count_clock_exhaustion",
        // The offer path increments a saturating diagnostic counter, reads the
        // candidate's Copy loop interval and matches the three exchange variants.
        // None of these operations transfers ownership or allocates.
        "count_refused_activation",
        "loop_interval",
        "occupied",
        // Phase 2's additions: the compiled step's slots, the prepared table, and the
        // one method that moves a control. Each is a field read or an assignment.
        // ControllerChange::slot and ControllerSlot::parameter are const field reads.
        "slot",
        "parameter",
        "prepared_nodes",
        "node",
        "out",
        "inputs",
        "in_place_safe",
        "kernel",
        "set_control",
        "bind",
        // The segment counter's own accessors: a field read, a comparison with zero, and
        // a saturating decrement.
        "is_finished",
        "spent",
        // The binding a step resolved at admission, read rather than recomputed.
        "order",
        "bindings",
        // P02-T007's additions, all field reads on `Copy` types: the plan's note address
        // table, a position's offset inside its quantum — a remainder — and the control
        // value a note edge names, which is a match over two variants returning a
        // constant.
        "note_targets",
        "quantum_offset",
        "value",
    ];

    // Module-qualified exceptions are justified individually by their full paths.
    //
    // `Kernel::is_same` backs `NodeStep::same_kernel`, which compares two *schedules* —
    // a compile-time question a test asks, never something a quantum does. It lives in
    // `kernels.rs` because `Kernel`'s pointer is private to that module: the comparison
    // had to move in when the pointer stopped being nameable from outside it.
    //
    // Justified on its own terms as well as by not being reached: it compares two
    // function addresses. It cannot allocate, lock, panic, or reach a device.
    let qualified_calls = [
        // Fixed arrays and fixed-width byte reinterpretation for the authored noise seed.
        "std::array::from_fn",
        "u64::to_le_bytes",
        "u32::from_le_bytes",
        "f32::fract",
        "f32::log2",
        // Eight-line Hadamard sign calculation.
        "usize::count_ones",
        "std::ptr::fn_addr_eq",
        // Borrowed selector identity only: compares addresses without dereferencing,
        // allocating, changing ownership, locking, or invoking user equality code.
        "std::ptr::eq",
        // ADR-0050's adoption exchanges the candidate's vectors with the scheduler's live
        // ones rather than building a second value, which is what keeps the audio thread
        // from allocating a container for the retired state. Both are moves between values
        // the caller already owns: no allocator call, no lock, no panic. They are justified
        // by their full paths rather than by the bare-name list, so `take` and `swap` on
        // some other receiver would still have to answer for themselves.
        "core::mem::take",
        "core::mem::swap",
        // Pinned libm 0.2.16 is no_std software scalar math with no allocator,
        // locks, I/O or logging. These exact functions are the portable note
        // profile; Host run::<false> statically discards the portable arms.
        // The pin/feature control below makes a dependency change requalify it.
        "libm::fmodf",
        "libm::powf",
        "libm::sqrtf",
        "libm::expf",
        "libm::logf",
        "libm::sinf",
        "libm::cosf",
        "libm::tanf",
        "libm::atanf",
        "libm::atan2f",
        "libm::tanhf",
        "libm::exp2f",
        "libm::floor",
        "libm::fmod",
        "libm::log2f",
        "libm::log10f",
        "core::sync::atomic::fence",
    ];

    let mut unresolved: Vec<String> = Vec::new();
    let mut store_calls = 0;
    let bytes: Vec<char> = source.chars().collect();
    for (index, character) in bytes.iter().enumerate() {
        if *character != '(' {
            continue;
        }
        // The identifier immediately before the parenthesis, if any.
        let mut start = index;
        while start > 0
            && bytes
                .get(start - 1)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
        {
            start -= 1;
        }
        if start == index {
            continue;
        }
        let name: String = bytes[start..index].iter().collect();
        if name.chars().next().is_some_and(char::is_uppercase) {
            // A tuple-struct or enum-variant construction, not a call.
            continue;
        }
        if name == "store" {
            store_calls += 1;
        }

        // A **module-qualified** call reaches out of this file whatever it is named, and
        // matching only the final identifier would accept `crate::elsewhere::fault(..)`
        // through a local `fn fault`. The qualifier decides: `Type::new(..)` is a
        // constructor on a `Copy` newtype, `module::helper(..)` is code this check
        // cannot see.
        let qualifier: String = bytes[..start]
            .iter()
            .rev()
            .take_while(|c| c.is_alphanumeric() || **c == '_' || **c == ':')
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        // Rust's primitives are types whose names are lowercase, so they are the one
        // qualifier that looks like a module and is not one. `u32::try_from` and
        // `f64::from` are conversions on `Copy` values.
        let primitives = [
            "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
            "f32", "f64", "bool", "char", "str",
        ];
        if qualifier.ends_with("::") {
            let owner = qualifier.trim_end_matches("::").rsplit("::").next();
            let is_module = owner.is_some_and(|segment| {
                !primitives.contains(&segment)
                    && segment
                        .chars()
                        .next()
                        .is_some_and(|first| first.is_lowercase() || first == '_')
            });
            // A qualifier that names a **region module** is not a reach outside the
            // checked region: `kernels::bind` is code this scan reads, and refusing it
            // would mean the loop could not call a kernel at all. Anything else
            // module-qualified is exactly what the scan cannot see.
            let region_module = owner.is_some_and(|segment| REGION_MODULES.contains(&segment));
            let qualified = format!("{qualifier}{name}");
            // Justified by its full path, so it is settled here rather than falling
            // through to the bare-name lists — which would admit the same identifier on
            // any receiver.
            if qualified_calls.contains(&qualified.as_str()) {
                continue;
            }
            if is_module && !region_module && !unresolved.contains(&qualified) {
                unresolved.push(qualified);
                continue;
            }
        }
        if syntax.contains(&name.as_str())
            || std_calls.contains(&name.as_str())
            || crate_accessors.contains(&name.as_str())
            || defined.contains(&name)
        {
            continue;
        }
        if !unresolved.contains(&name) {
            unresolved.push(name);
        }
    }

    let telemetry_store_calls = read_region_file("src/observe/transport/hot.rs")
        .matches(".store(")
        .count();
    assert_eq!(
        telemetry_store_calls, 26,
        "checked lock-free atomic stores in src/observe/transport/hot.rs"
    );
    assert_eq!(
        store_calls,
        8 + telemetry_store_calls,
        "the five terminal-fault stores, two Panic stores, continuation terminal halt, and lock-free telemetry stores remain in the scanned region"
    );
    assert!(
        unresolved.is_empty(),
        "the render loop calls names that are neither defined in hot.rs nor justified in \
         this test's allowlist, so the real-time guarantee does not cover them: {unresolved:?}"
    );

    // A control: the scan has to be finding calls at all.
    assert!(
        defined.iter().any(|name| name == "render_quantum"),
        "the definition scan found no `render_quantum`, so it is not reading this file"
    );
}

#[test]
fn the_render_loop_imports_no_free_function() {
    // The half of reachability a name scan *can* settle. Every `use` in the hot path
    // must name a type, a trait, or a constant — all of which start with an uppercase
    // letter — so a free function cannot be brought into scope to be called. That is the
    // loophole the check above would otherwise leave wide: a lowercase import is the one
    // way to call code elsewhere without a receiver this file already holds.
    // Whole items, not lines: `render/hot.rs` already has a multiline brace import, and a
    // line-based scan would skip every name inside it — which is precisely where a
    // lowercase helper would be added.
    let mut imported_functions = Vec::new();
    let mut seen_by_file = Vec::new();

    for (file, source) in region_sources() {
        let source = strip_comments(&source).replace('\n', " ");
        let mut seen = 0;
        for item in source.split(';') {
            let trimmed = item.trim();
            let Some(rest) = trimmed.strip_prefix("use ") else {
                continue;
            };
            seen += 1;
            let names = rest.replace(['{', '}'], " ");
            for name in names.split([',', ' ']) {
                let Some(last) = name.rsplit("::").next() else {
                    continue;
                };
                let last = last.trim();
                if last.is_empty() || last == "self" || last == "super" || last == "crate" {
                    continue;
                }
                if scanned_vm_import(file, rest, last) {
                    continue;
                }
                // A glob is worse than a lowercase name: it brings in whatever the other
                // module has, including free functions whose names collide with the
                // accessors the call scan allows. A **region module** is the exception,
                // and the only one: importing `kernels` is how the loop reaches the
                // function table, and everything in it is scanned by this file.
                if last == "*"
                    || (last.chars().next().is_some_and(char::is_lowercase)
                        && !REGION_MODULES.contains(&last))
                {
                    imported_functions.push(format!("{file}: {last}"));
                }
            }
        }
        seen_by_file.push((file, seen));
    }

    assert!(
        imported_functions.is_empty(),
        "the render loop imports lowercase names, which are functions or modules rather \
         than types: {imported_functions:?}"
    );

    // The control: a scan that found nothing at all would also pass the assertion above.
    // Each file has its own floor, so the renderer alone cannot satisfy the control for
    // a scheduler or kernel file that was accidentally removed from `REGION`.
    for (required, floor) in [
        ("src/render/hot.rs", 6),
        ("src/render/slot.rs", 2),
        ("src/observe/hot.rs", 3),
        ("src/schedule/hot.rs", 2),
        ("src/publish/hot.rs", 2),
        ("src/identity/hot.rs", 2),
        ("src/node/kernels.rs", 3),
    ] {
        let seen = seen_by_file
            .iter()
            .find(|(file, _)| *file == required)
            .map(|(_, seen)| *seen)
            .unwrap_or(0);
        assert!(
            seen >= floor,
            "the import scan found {seen} `use` items in {required}, below its control floor \
             {floor}"
        );
    }
}

/// The modules of the region, as they are named in a `use` or a call qualifier.
///
/// A call into one of these is not a reach outside the checked region: this file reads
/// them. Adding a name here without adding its file to [`REGION`] would be the whole
/// check going quietly hollow, and
/// [`the_region_modules_are_all_scanned`] is what stops that.
const REGION_MODULES: [&str; 14] = [
    "wavetable",
    "spatial",
    "sid",
    "tract",
    "choir",
    "spectral",
    "convolution",
    "voice",
    "dsp",
    "dsp_math",
    "kernels",
    "hot",
    "bytecode",
    "hash",
];

#[test]
fn the_region_modules_are_all_scanned() {
    // The two lists have to agree, or the call scan would wave through a module nobody
    // reads. `kernels` is `src/node/kernels.rs`; the mapping is by file name.
    for module in REGION_MODULES {
        assert!(
            REGION
                .iter()
                .any(|file| file.ends_with(&format!("/{module}.rs"))),
            "`{module}` is trusted by the call and import scans but is not in the scanned region"
        );
    }
    // Pin engine-local `src/hash.rs` explicitly so the `"hash"` check above cannot be
    // satisfied solely by the `../script/src/hash.rs` VM entry.
    assert!(
        REGION.contains(&"src/hash.rs"),
        "engine-local `src/hash.rs` must remain in `REGION`"
    );
}

#[test]
fn a_kernel_composes_nothing_and_the_law_is_applied_in_one_place() {
    // `SOUND-INV-023`'s last clause, by scan. A kernel reads one resolved value: the kernel
    // file names no law, calls no composition, and carries neither exponential the two
    // exponential laws are made of. And the law's arithmetic is defined once, in the slot
    // module, so two native kinds cannot compose one law differently — neither composes,
    // and there is one `resolve` to disagree with.
    let kernels = strip_comments(&read_region_file("src/node/kernels.rs"));
    for forbidden in [
        "ModulationLaw",
        "SlotState",
        ".resolve(",
        "write_override",
        ".exp2(",
        ".powf(",
        "hold_to_domain",
    ] {
        assert!(
            !kernels.contains(forbidden),
            "node/kernels.rs contains `{forbidden}`: a kernel is composing, which              `SOUND-INV-023` forbids"
        );
    }

    // Nor does any other file of the region outside the renderer. Those may use an
    // exponential for a table, a signal inlet or an authored shape.
    for (file, source) in region_sources() {
        if file.contains("/render/") {
            continue;
        }
        let code = strip_comments(&source);
        for forbidden in ["ModulationLaw", "write_override", "hold_to_domain"] {
            assert!(!code.contains(forbidden), "{file} contains `{forbidden}`");
        }
    }

    // The control: the slot file does contain every one of those, so the scan above is
    // looking for names that exist.
    let slot = strip_comments(&read_region_file("src/render/slot.rs"));
    for expected in [
        "ModulationLaw",
        "SlotState",
        "write_override",
        ".exp2(",
        ".powf(",
        "hold_to_domain",
    ] {
        assert!(
            slot.contains(expected),
            "render/slot.rs does not contain `{expected}`, so the kernel scan is looking for              a name nothing uses"
        );
    }

    // Every `clamp` in the region has two literal bounds, which is the condition under
    // which `f32::clamp` cannot panic and the reason the call scan carries it. A bound that
    // is a name — a value the caller computed — is what this refuses.
    let literal_clamp = regex_free_literal_clamp;
    for (file, source) in region_sources() {
        for (line_number, line) in code_lines(&source) {
            let mut rest = line.as_str();
            while let Some(at) = rest.find(".clamp(") {
                let args = &rest[at + ".clamp(".len()..];
                assert!(
                    literal_clamp(args),
                    "{file}:{line_number}: `{}` clamps to a bound that is not a literal, which is \
                     the one way `f32::clamp` can panic on the audio thread",
                    line.trim()
                );
                rest = args;
            }
        }
    }

    // One definition of the law's arithmetic in the whole crate, and it is the slot's.
    let mut definitions = Vec::new();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![root];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("the source tree is readable") {
            let path = entry.expect("a readable entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("a readable file");
                if strip_comments(&text).contains("fn resolve(self, base: ParameterValue") {
                    definitions.push(path);
                }
            }
        }
    }
    assert_eq!(
        definitions.len(),
        1,
        "the law's arithmetic is defined in {definitions:?}; `SOUND-INV-023` puts it in one          place"
    );
    assert!(
        definitions[0].ends_with("render/slot.rs"),
        "the law's arithmetic is defined in {:?} rather than the slot",
        definitions[0]
    );
}

/// Whether `args` — the text after `.clamp(` — opens with two numeric literals and a
/// closing parenthesis: `0.0, 1.0)`, `-1.0, 1.0)`, or with an `f32` suffix.
fn regex_free_literal_clamp(args: &str) -> bool {
    let Some((inside, _)) = args.split_once(')') else {
        return false;
    };
    let mut bounds = inside.split(',');
    let (Some(low), Some(high), None) = (bounds.next(), bounds.next(), bounds.next()) else {
        return false;
    };
    let is_literal = |text: &str| {
        let text = text.trim().trim_end_matches("_f32").trim_end_matches("f32");
        !text.is_empty()
            && text
                .strip_prefix('-')
                .unwrap_or(text)
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '_')
    };
    is_literal(low) && is_literal(high)
}

/// A `Kernel` cannot be built outside `node::kernels`, and this checks what follows from
/// that but is not implied by it.
///
/// # What changed, and why this test is smaller than it was
///
/// `SOUND-INV-013` says every kernel reachable from the render loop lives in this crate.
/// An earlier form of this check scanned `node.rs` for `kernel: kernels::…` and compared
/// the names it found against the functions defined in `kernels.rs`. That caught a
/// registered name that was not a kernel — but it was keyed on the path it expected, so a
/// descriptor written against *any other* path was invisible to it rather than caught.
/// The specification recorded that as an open gap.
///
/// [`Kernel`](perty_engine::node::kernels::Kernel) is now a newtype whose field is
/// private to `kernels.rs`, so a `Kernel` can only be **constructed there**. A descriptor
/// anywhere else naming any function **does not compile** — verified by mutation: it
/// fails with `E0423, cannot initialize a tuple struct which contains private fields`.
///
/// **That is all rustc carries.** An in-module `Kernel(foreign)` is perfectly well typed,
/// so privacy does not by itself say the declared constants are the only kernels that
/// exist. This test goes after that by reading the source: it rejects the construction
/// spellings it recognises, and checks the registry entries and constants it can parse
/// agree in both directions. Both are scans, and the specification's *Unresolved
/// questions* records what a scan for a grammar cannot be.
#[test]
fn the_kernel_registry_is_closed_and_no_scanned_form_forges_a_kernel() {
    let kernels = strip_comments(&read_region_file("src/node/kernels.rs"));
    let registry = strip_comments(&read_region_file("src/node.rs"));

    // --- What the type system leaves open: a `Kernel` built here over a foreign fn. ---
    //
    // Privacy makes rustc refuse a descriptor naming a function outside this module, and
    // that is the whole of the compiler's contribution. It is **not** the guarantee that
    // only the nine constants exist: code *inside* `kernels.rs` can construct a `Kernel`
    // over any function it can name, and export it.
    //
    // So this scans the file's construction sites, and each must be a declared constant.
    // The field is private, so there are none anywhere else — but the scan itself reads
    // *source forms*, and successive review passes each found another valid spelling it
    // did not recognise: `-> Option<Self>`, an associated `const … : Self`, functional
    // record syntax `Self { 0: … }`, a type alias. Nine spellings are mutation-checked
    // and the brace forms and aliases are covered, and it is still a scan for a grammar
    // rather than a proof. The specification records that boundary rather than implying
    // it away.
    // Construction is `Kernel(…)` or `Kernel { … }` anywhere in the file, and the same
    // two spellings of `Self` inside an `impl Kernel` block — elsewhere in this file
    // `Self` is some other type, and the kernel file has several. `Self { 0: … }` is
    // valid for a tuple struct and is why the brace forms are matched too.
    let constructs = |line: &str| {
        line.contains("Kernel(") || line.contains("Kernel {") && !line.contains("impl Kernel {")
    };
    let mut construction_sites: Vec<&str> = kernels
        .lines()
        .map(str::trim)
        .filter(|line| constructs(line))
        .collect();
    for block in kernels.split("impl Kernel {").skip(1) {
        let body = block.split("\n}").next().unwrap_or("");
        construction_sites.extend(body.lines().map(str::trim).filter(|line| {
            (line.contains("Self(") || line.contains("Self {")) && !constructs(line)
        }));
    }
    assert!(
        construction_sites.len() > 1,
        "found {} construction sites, so this scan is not reading the kernel file",
        construction_sites.len()
    );
    for line in &construction_sites {
        let is_declaration = *line == "pub struct Kernel(KernelFn);";
        let is_constant = line.starts_with("pub const ") && line.contains(": Kernel = Kernel(");
        assert!(
            is_declaration || is_constant,
            "`{line}` constructs a `Kernel` somewhere other than a declared constant. \
             Privacy stops a *descriptor* naming a foreign function, but code in this \
             module can still wrap one and export it, so every construction site has to \
             be one of the constants"
        );
    }
    // An alias would let a construction wear a name this scan does not look for.
    assert!(
        !kernels.contains("Kernel as "),
        "`Kernel` is aliased in the kernel file, which puts a construction beyond the \
         reach of the scan above"
    );

    // --- The functions, the constants and the entries this scan can parse agree. ---
    let defined: Vec<String> = kernels
        .split("pub fn ")
        .skip(1)
        .filter_map(|rest| {
            let name = rest.split(['(', '<']).next()?.trim().to_owned();
            // A kernel is a **free function** with the kernel signature. Two things are
            // excluded and both are in this file: `bind`, which the loop calls directly
            // and which has a different signature, and `Kernel::run`, which takes `self`
            // and *invokes* a kernel rather than being one. ADR-0004 clause 5 is what
            // makes the `self` test decisive — a kernel never takes one.
            //
            // Matched with whitespace removed. `cargo fmt --check` is in the gate, so a
            // differently spaced signature would be caught there too — but a check that
            // silently stops recognising a kernel because someone wrote one space fewer
            // is a check that fails open, and this one must not.
            let parameters: String = rest
                .split_once('(')?
                .1
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let takes_self = parameters.starts_with("self")
                || parameters.starts_with("&self")
                || parameters.starts_with("&mutself");
            (parameters.contains("io:&mutNodeIo") && !takes_self).then_some(name)
        })
        .collect();
    assert!(
        defined.len() > 3,
        "found {} kernels, so this scan is not reading the kernel file",
        defined.len()
    );

    // `pub const NAME: Kernel = Kernel(function);`
    let constants: Vec<(String, String)> = kernels
        .split("pub const ")
        .skip(1)
        .filter_map(|rest| {
            let (head, tail) = rest.split_once(": Kernel = Kernel(")?;
            Some((
                head.trim().to_owned(),
                tail.split(')').next()?.trim().to_owned(),
            ))
        })
        .collect();
    assert_eq!(
        constants.len(),
        defined.len(),
        "{} kernel functions but {} registrable constants; every kernel needs exactly one",
        defined.len(),
        constants.len()
    );
    for (name, wraps) in &constants {
        assert!(
            defined.contains(wraps),
            "`{name}` wraps `{wraps}`, which is not a function with the kernel signature"
        );
    }
    for function in &defined {
        assert!(
            constants.iter().any(|(_, wraps)| wraps == function),
            "`{function}` has the kernel signature but no `Kernel` constant, so no \
             descriptor can reach it"
        );
    }

    // Every descriptor entry names one of those constants, and every constant is used.
    let entries: Vec<String> = registry
        .split("kernel: kernels::")
        .skip(1)
        .filter_map(|fragment| Some(fragment.split([',', ' ', '\n']).next()?.trim().to_owned()))
        .collect();
    assert!(
        !entries.is_empty(),
        "the registry scan found no `kernel: kernels::` entry, so it is not reading node.rs"
    );
    // No descriptor may spell its kernel any other way. The compiler already refuses a
    // *foreign* function; this refuses a local alias that would hide which constant is
    // meant from a reader of the registry.
    // Minus the field declarations, `kernel: Kernel`, which are not entries — and minus a
    // declaration-derived descriptor's `kernel: self.kernel`, which names no kernel at all:
    // it forwards the one its `NodeDeclaration` already named through `kernels::`, and
    // that naming is counted above. `P05-S001` introduced the form, and holding it to
    // exactly that spelling is what keeps a derivation from becoming a second path.
    let forwarded = registry.matches("kernel: self.kernel").count();
    assert!(
        forwarded <= 1,
        "a kernel is forwarded from a declaration in {forwarded} places; one derivation \
         is the design, more is a second registry"
    );
    assert_eq!(
        registry.matches("kernel: ").count()
            - registry.matches("kernel: Kernel").count()
            - forwarded,
        entries.len(),
        "a descriptor names its kernel by some path other than `kernels::`, so the \
         registry no longer reads as one list of named kernels"
    );
    for entry in &entries {
        assert!(
            constants.iter().any(|(name, _)| name == entry),
            "the registry names `kernels::{entry}`, which is not a `Kernel` constant"
        );
    }
    for (name, _) in &constants {
        assert!(
            entries.contains(name),
            "`{name}` is a registrable kernel that no descriptor uses, so it is dead code"
        );
    }
}

/// The source with comments and string literals removed.
///
/// Both would otherwise feed the scan: this file's own header names several forbidden
/// constructs, and a diagnostic's message text contains parentheses.
fn strip_comments(source: &str) -> String {
    source
        .lines()
        .map(|line| {
            let code = line.split("//").next().unwrap_or("");
            let mut out = String::with_capacity(code.len());
            let mut in_string = false;
            let mut escaped = false;
            for character in code.chars() {
                match character {
                    '"' if !escaped => in_string = !in_string,
                    '\\' if in_string => escaped = !escaped,
                    _ => escaped = false,
                }
                if !in_string && character != '"' {
                    out.push(character);
                }
            }
            out
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `SOUND-INV-012`: adding a node adds no renderer control flow.
///
/// The region already names no `IrNodeKind` — `the_render_loop_makes_no_topology_or_naming_decision`
/// forbids it — so the loop cannot branch on a kind. What that leaves is a second way in:
/// a kind called differently, either through a second dispatch site or by a kernel named
/// directly from the loop. Both are source forms, and both are held here: the hot path
/// dispatches through exactly one `Kernel::run` site, and names no kernel but the
/// kind-independent seam `kernels::bind`.
#[test]
fn the_render_loop_dispatches_every_node_through_one_site() {
    let lines = code_lines(&hot_path_source());
    let dispatch_sites: Vec<&(usize, String)> = lines
        .iter()
        .filter(|(_, line)| line.contains(".kernel().run("))
        .collect();
    assert_eq!(
        dispatch_sites.len(),
        1,
        "the render loop must reach every kernel through one dispatch site, found: {dispatch_sites:?}"
    );

    // Any other `.run(` is a kernel value invoked outside prepared dispatch —
    // `kernels::SAW.run(..)` reaches a kind by name while leaving the count above at one,
    // which an independent review pointed out — so every `.run(` must be that one site.
    let other_runs: Vec<String> = lines
        .iter()
        .filter(|(_, line)| line.contains(".run(") && !line.contains(".kernel().run("))
        .map(|(line_number, line)| format!("{line_number}: {line}"))
        .collect();
    assert!(
        other_runs.is_empty(),
        "the render loop must invoke no kernel value but the dispatched one:\n  {}",
        other_runs.join("\n  ")
    );

    // And no kernel is named at all: a `kernels::` path may reach the kind-independent
    // seam `bind` or a type, never a function call or a `Kernel` constant. A constant is
    // spelled in capitals, a type in camel case, so the spelling decides.
    let named_kernels: Vec<String> = lines
        .iter()
        .filter_map(|(line_number, line)| {
            let start = line.find("kernels::")?;
            let rest = &line[start + "kernels::".len()..];
            let identifier: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let called = rest[identifier.len()..].starts_with('(');
            let constant = !identifier.is_empty()
                && identifier
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            ((called && identifier != "bind") || constant).then(|| format!("{line_number}: {line}"))
        })
        .collect();
    assert!(
        named_kernels.is_empty(),
        "the render loop must name no kernel; a kind reached by name is control flow the \
         registry did not add:\n  {}",
        named_kernels.join("\n  ")
    );
}

// The existing VM imports these functions from these exact source files. Their bodies
// participate in all the same scans; an external helper cannot inherit a name waiver.
const SCANNED_VM_IMPORTS: [(&str, &str, &str, &str); 6] = [
    (
        "../script/src/eval.rs",
        "splitmix64",
        "crate::hash::",
        "../script/src/hash.rs",
    ),
    (
        "../script/src/eval.rs",
        "splitmix64_unit",
        "crate::hash::",
        "../script/src/hash.rs",
    ),
    (
        "../script/src/eval.rs",
        "finite_or_zero",
        "crate::bytecode::",
        "../script/src/bytecode.rs",
    ),
    (
        "../script/src/eval.rs",
        "safe_div",
        "crate::bytecode::",
        "../script/src/bytecode.rs",
    ),
    (
        "../script/src/eval.rs",
        "portable_min",
        "crate::bytecode::",
        "../script/src/bytecode.rs",
    ),
    (
        "../script/src/eval.rs",
        "portable_max",
        "crate::bytecode::",
        "../script/src/bytecode.rs",
    ),
];
#[test]
fn the_vm_imports_have_scanned_definitions() {
    for (importer, name, _, definition) in SCANNED_VM_IMPORTS {
        assert!(REGION.contains(&importer));
        assert!(REGION.contains(&definition));
        assert!(read_region_file(definition).contains(&format!("fn {name}(")));
    }
}

#[test]
fn portable_math_qualification_requires_the_pinned_software_dependency() {
    let manifest = read_region_file("../../Cargo.toml");
    assert!(manifest.lines().any(|line| line == "libm = { version = \"=0.2.16\", default-features = false, features = [\"force-soft-floats\"] }"));
}
