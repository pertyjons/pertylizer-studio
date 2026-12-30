//! Symbolic analysis of captured patterns.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::midi::MidiNote;
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority,
        operations::{
            ApplicationCore, ApplicationLimits, DocumentByteCount, HistoryUnitCount,
            OperationCount, PreparationByteCount, RetainedAssetByteCount,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
        symbolic::{
            AuthoredNoteCount, ChordQuality, SymbolicError, SymbolicLimits, analyze_pattern,
        },
    },
    document::ProjectCandidate,
    identity::PatternId,
    note_grid::PitchClass,
    notes::ClipTick,
};

fn limits() -> SymbolicLimits {
    SymbolicLimits {
        notes: AuthoredNoteCount::new(32),
    }
}
fn candidate(pitches: &[u8]) -> (ProjectCandidate, CanonicalAssets) {
    let (mut candidate, assets) = canonical_fixture::fixture();
    let template = candidate.patterns[0].notes[0].clone();
    candidate.patterns[0].notes.clear();
    candidate.patterns[0].note_order.clear();
    let authority = AllocationAuthority::open(candidate.allocation.clone());
    let mut batch = authority.begin();
    for &pitch in pitches {
        assert!(pitch <= 127);
        let mut note = template.clone();
        note.id = batch.allocate().unwrap();
        note.pitch = MidiNote::new(pitch).unwrap();
        candidate.patterns[0].note_order.push(note.id);
        candidate.patterns[0].notes.push(note);
    }
    candidate.allocation = batch.candidate_snapshot(&authority).unwrap();
    (candidate, assets)
}
fn open(candidate: ProjectCandidate, assets: CanonicalAssets) -> ApplicationCore {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    ApplicationCore::new(
        owner,
        ApplicationLimits {
            operations: OperationCount::new(64),
            document_bytes: DocumentByteCount::new(1_000_000),
            history_units: HistoryUnitCount::new(8),
            history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
            preparation_bytes: PreparationByteCount::new(4_000_000),
        },
    )
    .unwrap()
}
fn core(pitches: &[u8]) -> ApplicationCore {
    let (candidate, assets) = candidate(pitches);
    open(candidate, assets)
}
fn pattern(snapshot: &ProjectSnapshot) -> PatternId {
    snapshot.document().data().patterns[0].id
}
fn class(value: u8) -> PitchClass {
    PitchClass::try_from(value).unwrap()
}

#[test]
fn authored_collection_finds_inverted_major_triad_and_preserves_scale_ambiguity() {
    let (mut data, assets) = candidate(&[55, 60, 64, 72]);
    // Hidden authored onsets are retained and analyzed instead of silently clipped.
    data.patterns[0].notes[3].start = ClipTick::new(2000);
    let core = open(data, assets);
    let snapshot = core.snapshot();
    let analysis = analyze_pattern(&snapshot, pattern(&snapshot), limits()).unwrap();
    assert_eq!(analysis.revision(), snapshot.revision());
    assert_eq!(analysis.note_count().get(), 4);
    assert_eq!(
        analysis.pitch_range().unwrap().low(),
        MidiNote::new(55).unwrap()
    );
    assert_eq!(
        analysis.pitch_range().unwrap().high(),
        MidiNote::new(72).unwrap()
    );
    assert_eq!(analysis.pitch_classes(), &[class(0), class(4), class(7)]);
    assert_eq!(analysis.class_count(class(0)).get(), 2);
    assert_eq!(analysis.chord_candidates().len(), 1);
    assert_eq!(analysis.chord_candidates()[0].root, class(0));
    assert_eq!(analysis.chord_candidates()[0].quality, ChordQuality::Major);
    assert!(core.history().is_empty());
}

#[test]
fn ambiguous_sixth_and_seventh_collections_return_both_roots() {
    let core = core(&[60, 64, 67, 69]);
    let snapshot = core.snapshot();
    let result = analyze_pattern(&snapshot, pattern(&snapshot), limits()).unwrap();
    assert!(
        result
            .chord_candidates()
            .iter()
            .any(|chord| chord.root == class(0) && chord.quality == ChordQuality::MajorSixth)
    );
    assert!(
        result
            .chord_candidates()
            .iter()
            .any(|chord| chord.root == class(9) && chord.quality == ChordQuality::MinorSeventh)
    );
}

#[test]
fn empty_and_chromatic_collections_do_not_fabricate_a_chord() {
    let core = core(&[]);
    let snapshot = core.snapshot();
    let empty = analyze_pattern(
        &snapshot,
        pattern(&snapshot),
        SymbolicLimits {
            notes: AuthoredNoteCount::new(0),
        },
    )
    .unwrap();
    assert_eq!(empty.note_count().get(), 0);
    assert!(empty.pitch_range().is_none());
    assert!(empty.pitch_classes().is_empty());
    assert!(empty.chord_candidates().is_empty());
    let core = self::core(&(60..72).collect::<Vec<_>>());
    let snapshot = core.snapshot();
    let chromatic = analyze_pattern(&snapshot, pattern(&snapshot), limits()).unwrap();
    assert!(chromatic.chord_candidates().is_empty());
}

#[test]
fn analysis_is_independent_of_authored_order_and_never_uses_note_duration_as_weight() {
    let (mut data, assets) = candidate(&[60, 64, 67]);
    data.patterns[0].notes[1].duration = None;
    let first = open(data.clone(), assets.clone());
    data.patterns[0].notes.reverse();
    data.patterns[0].note_order.reverse();
    let second = open(data, assets);
    let one = analyze_pattern(&first.snapshot(), pattern(&first.snapshot()), limits()).unwrap();
    let two = analyze_pattern(&second.snapshot(), pattern(&second.snapshot()), limits()).unwrap();
    assert_eq!(one.pitch_classes(), two.pitch_classes());
    assert_eq!(one.chord_candidates(), two.chord_candidates());
}

#[test]
fn analysis_refuses_a_missing_pattern_and_too_many_notes() {
    let snapshot = core(&[60, 64, 67]).snapshot();
    let small = SymbolicLimits {
        notes: AuthoredNoteCount::new(2),
    };
    assert!(
        matches!(analyze_pattern(&snapshot, pattern(&snapshot), small), Err(SymbolicError::NoteLimit { required, .. }) if required.get() == 3)
    );
    let absent = PatternId::try_from(999_999).unwrap();
    assert!(
        matches!(analyze_pattern(&snapshot, absent, limits()), Err(SymbolicError::PatternMissing(id)) if id == absent)
    );
}
