//! Canonical symbolic results and composition proposals through the real mutation boundary.
#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;

use perty_core::MidiNote;
use perty_project::{
    assets::CanonicalAssets,
    authoring::{
        AllocationAuthority,
        application::ApplicationService,
        operations::{
            AffectedReference, ApplicationCore, ApplicationLimits, AtomicEdit, DiagnosticCode,
            DocumentByteCount, HistoryUnitCount, OperationCount, OperationEffect,
            PreparationByteCount, ProjectOperation, RetainedAssetByteCount,
        },
        revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
        symbolic::{
            AuthoredNoteCount, ChordQuality, NoteSelection, ScaleMode, SymbolicError,
            SymbolicLimits, analyze_pattern, propose_transpose,
        },
    },
    document::ProjectCandidate,
    identity::{NoteId, PatternId},
    identity_table::EntityIdentity,
    note_grid::{ChromaticInterval, PitchClass},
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
fn open(candidate: ProjectCandidate, assets: CanonicalAssets) -> ApplicationService<()> {
    let owner = OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(candidate, assets)
        .unwrap();
    let core = ApplicationCore::new(
        owner,
        ApplicationLimits {
            operations: OperationCount::new(64),
            document_bytes: DocumentByteCount::new(1_000_000),
            history_units: HistoryUnitCount::new(8),
            history_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            restoration_bytes: perty_project::authoring::operations::HistoryByteCount::new(1 << 30),
            retained_asset_bytes: RetainedAssetByteCount::new(1_000_000),
            preparation_bytes: PreparationByteCount::new(4_000_000),
            copy_entities: perty_project::authoring::copy::CopyEntityCount::new(4096),
            copy_choices: perty_project::authoring::copy::CopyChoiceCount::new(4096),
        },
    )
    .unwrap();
    ApplicationService::new(core)
}
fn core(pitches: &[u8]) -> ApplicationService<()> {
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
    let snapshot = core.read().snapshot().clone();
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
    let best = analysis.scale_candidates()[0].matched;
    assert_eq!(best.get(), 4);
    assert!(
        analysis
            .scale_candidates()
            .iter()
            .any(|scale| scale.tonic == class(0)
                && scale.mode == ScaleMode::Major
                && scale.matched == best)
    );
    assert!(
        analysis
            .scale_candidates()
            .iter()
            .any(|scale| scale.tonic == class(9)
                && scale.mode == ScaleMode::NaturalMinor
                && scale.matched == best)
    );
    assert!(
        analysis
            .scale_candidates()
            .windows(2)
            .all(|pair| pair[0].matched >= pair[1].matched)
    );
    assert!(core.history().is_empty());
}

#[test]
fn ambiguous_sixth_and_seventh_collections_return_both_roots() {
    let core = core(&[60, 64, 67, 69]);
    let snapshot = core.read().snapshot().clone();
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
fn empty_and_chromatic_collections_do_not_fabricate_a_unique_key_or_chord() {
    let core = core(&[]);
    let snapshot = core.read().snapshot().clone();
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
    assert!(empty.scale_candidates().is_empty());
    let core = self::core(&(60..72).collect::<Vec<_>>());
    let snapshot = core.read().snapshot().clone();
    let chromatic = analyze_pattern(&snapshot, pattern(&snapshot), limits()).unwrap();
    assert!(chromatic.chord_candidates().is_empty());
    assert_eq!(chromatic.scale_candidates().len(), 24);
    assert!(
        chromatic
            .scale_candidates()
            .iter()
            .all(|scale| scale.matched.get() == 7 && scale.total.get() == 12)
    );
}

#[test]
fn analysis_is_independent_of_authored_order_and_never_uses_note_duration_as_weight() {
    let (mut data, assets) = candidate(&[60, 64, 67]);
    data.patterns[0].notes[1].duration = None;
    let first = open(data.clone(), assets.clone());
    data.patterns[0].notes.reverse();
    data.patterns[0].note_order.reverse();
    let second = open(data, assets);
    let one = analyze_pattern(
        &first.read().snapshot().clone(),
        pattern(&first.read().snapshot().clone()),
        limits(),
    )
    .unwrap();
    let two = analyze_pattern(
        &second.read().snapshot().clone(),
        pattern(&second.read().snapshot().clone()),
        limits(),
    )
    .unwrap();
    assert_eq!(one.pitch_classes(), two.pitch_classes());
    assert_eq!(one.chord_candidates(), two.chord_candidates());
    assert_eq!(one.scale_candidates(), two.scale_candidates());
    assert!(
        one.scale_candidates()
            .iter()
            .all(|scale| scale.total.get() == 3)
    );
}

#[test]
fn transpose_proposal_commits_real_notes_as_one_revision_without_allocating_ids() {
    let (mut data, assets) = candidate(&[60, 64, 67]);
    data.patterns[0].notes[0].glide = Some(perty_project::notes::NoteGlide {
        from: perty_project::notes::GlideFrom::Pitch(MidiNote::new(48).unwrap()),
        time: perty_project::values::NoteTime::try_from(
            perty_core::Milliseconds::new(250.0).unwrap(),
        )
        .unwrap(),
        interpolation: perty_project::notes::GlideInterpolation::Continuous,
    });
    let mut core = open(data, assets);
    let before = core.read().snapshot().clone();
    let pattern = pattern(&before);
    let proposal = propose_transpose(
        before.clone(),
        pattern,
        NoteSelection::All,
        ChromaticInterval::new(7),
        limits(),
    )
    .unwrap();
    assert_eq!(proposal.expected_revision(), before.revision().expected());
    assert_eq!(proposal.operations().len(), 3);
    assert_eq!(core.read().snapshot().clone().document(), before.document());
    let result = proposal.apply(&mut core).unwrap();
    let result = result.operation();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert!(result.diagnostics().is_empty());
    assert!(result.created().is_empty());
    let mut affected: Vec<_> = before.document().data().patterns[0]
        .note_order
        .iter()
        .map(|id| EntityIdentity::of(*id))
        .collect();
    affected.sort();
    assert_eq!(
        result.affected(),
        affected
            .iter()
            .copied()
            .map(AffectedReference::Entity)
            .collect::<Vec<_>>()
    );
    let after = core.read().snapshot().clone();
    let mut expected = before.document().candidate();
    for (note, pitch) in expected.patterns[0].notes.iter_mut().zip([67, 71, 74]) {
        note.pitch = MidiNote::new(pitch).unwrap();
    }
    assert_eq!(
        after.document(),
        &expected.validate(before.assets()).unwrap()
    );
    assert_eq!(
        after.revision().ordinal().as_u64(),
        before.revision().ordinal().as_u64() + 1
    );
    assert_eq!(core.history().len(), 1);
    assert_eq!(core.history()[0].before().document(), before.document());
    assert_eq!(core.history()[0].after().document(), after.document());
    let ticket = core.begin_compilation().unwrap().unwrap();
    assert_eq!(ticket.snapshot().revision(), after.revision());
    assert_eq!(ticket.snapshot().document(), after.document());
}

#[test]
fn selected_transpose_uses_stable_ids_and_authored_order() {
    let mut core = core(&[60, 64, 67]);
    let before = core.read().snapshot().clone();
    let ids = &before.document().data().patterns[0].note_order;
    let proposal = propose_transpose(
        before.clone(),
        pattern(&before),
        NoteSelection::Explicit(vec![ids[2], ids[0]]),
        ChromaticInterval::new(-12),
        limits(),
    )
    .unwrap();
    assert!(
        matches!(proposal.operations()[0], ProjectOperation::SetNotePitch { note, .. } if note == ids[0])
    );
    assert!(
        matches!(proposal.operations()[1], ProjectOperation::SetNotePitch { note, .. } if note == ids[2])
    );
    let result = proposal.apply(&mut core).unwrap();
    let result = result.operation();
    assert_eq!(result.effect(), OperationEffect::Complete);
    assert_eq!(
        core.read().snapshot().clone().document().data().patterns[0]
            .notes
            .iter()
            .map(|note| note.pitch.as_u8())
            .collect::<Vec<_>>(),
        vec![48, 64, 55]
    );
    assert_eq!(
        core.read().snapshot().clone().document().data().patterns[0].note_order,
        *ids
    );
}

#[test]
fn transpose_refuses_range_overflow_missing_or_duplicate_ids_without_partial_effect() {
    let core = core(&[60, 127]);
    let before = core.read().snapshot().clone();
    let pattern = pattern(&before);
    assert!(matches!(
        propose_transpose(
            before.clone(),
            pattern,
            NoteSelection::All,
            ChromaticInterval::new(1),
            limits()
        ),
        Err(SymbolicError::PitchRange { .. })
    ));
    let id = before.document().data().patterns[0].note_order[0];
    assert!(
        matches!(propose_transpose(before.clone(), pattern, NoteSelection::Explicit(vec![id,id]),
        ChromaticInterval::new(1), limits()), Err(SymbolicError::DuplicateSelection(note)) if note == id)
    );
    let missing = NoteId::try_from(999_999).unwrap();
    assert!(
        matches!(propose_transpose(before.clone(), pattern, NoteSelection::Explicit(vec![missing]),
        ChromaticInterval::new(1), limits()), Err(SymbolicError::NoteMissing { note, .. }) if note == missing)
    );
    assert_eq!(core.read().snapshot().clone().document(), before.document());
    assert_eq!(core.read().snapshot().clone().revision(), before.revision());
    assert!(core.history().is_empty());
    let low = self::core(&[0]);
    assert!(matches!(
        propose_transpose(
            low.read().snapshot().clone(),
            pattern,
            NoteSelection::All,
            ChromaticInterval::new(-1),
            limits()
        ),
        Err(SymbolicError::PitchRange { .. })
    ));
}

#[test]
fn stale_and_foreign_proposals_report_real_conflicts_without_overwriting_newer_notes() {
    let mut core = core(&[60, 64, 67]);
    let before = core.read().snapshot().clone();
    let pattern = pattern(&before);
    let proposal = propose_transpose(
        before.clone(),
        pattern,
        NoteSelection::All,
        ChromaticInterval::new(12),
        limits(),
    )
    .unwrap();
    let changed = core
        .execute(
            before.revision().expected(),
            AtomicEdit::single(ProjectOperation::SetNotePitch {
                pattern,
                note: before.document().data().patterns[0].note_order[0],
                pitch: MidiNote::new(61).unwrap(),
            }),
        )
        .unwrap();
    assert_eq!(changed.operation().effect(), OperationEffect::Complete);
    let current = core.read().snapshot().clone();
    let stale = proposal.apply(&mut core).unwrap();
    let stale = stale.operation();
    assert_eq!(stale.effect(), OperationEffect::None);
    assert_eq!(stale.diagnostics()[0].code, DiagnosticCode::StaleRevision);
    assert_eq!(stale.base_revision(), current.revision());
    assert_eq!(stale.result_revision(), current.revision());
    assert_eq!(
        core.read().snapshot().clone().document(),
        current.document()
    );
    assert_eq!(core.history().len(), 1);
    let mut foreign = self::core(&[60, 64, 67]);
    let foreign_before = foreign.read().snapshot().clone();
    let proposal = propose_transpose(
        before,
        pattern,
        NoteSelection::All,
        ChromaticInterval::new(7),
        limits(),
    )
    .unwrap();
    let refused = proposal.apply(&mut foreign).unwrap();
    let refused = refused.operation();
    assert_eq!(refused.effect(), OperationEffect::None);
    assert_eq!(
        refused.diagnostics()[0].code,
        DiagnosticCode::ForeignInstance
    );
    assert_eq!(
        foreign.read().snapshot().clone().document(),
        foreign_before.document()
    );
    assert!(foreign.history().is_empty());
}

#[test]
fn empty_and_zero_proposals_are_true_noops_and_analysis_limits_never_truncate() {
    let mut core = core(&[60, 64, 67]);
    let before = core.read().snapshot().clone();
    let pattern = pattern(&before);
    for (selection, interval) in [
        (NoteSelection::All, 0),
        (NoteSelection::Explicit(vec![]), 12),
    ] {
        let proposal = propose_transpose(
            before.clone(),
            pattern,
            selection,
            ChromaticInterval::new(interval),
            limits(),
        )
        .unwrap();
        assert!(proposal.operations().is_empty());
        let result = proposal.apply(&mut core).unwrap();
        let result = result.operation();
        assert_eq!(result.effect(), OperationEffect::None);
        assert!(result.diagnostics().is_empty());
        assert_eq!(core.read().snapshot().clone().revision(), before.revision());
        assert_eq!(core.read().snapshot().clone().document(), before.document());
    }
    assert!(core.history().is_empty());
    let small = SymbolicLimits {
        notes: AuthoredNoteCount::new(2),
    };
    assert!(
        matches!(analyze_pattern(&before, pattern, small), Err(SymbolicError::NoteLimit { required, .. }) if required.get() == 3)
    );
    assert!(matches!(
        propose_transpose(
            before.clone(),
            pattern,
            NoteSelection::All,
            ChromaticInterval::new(1),
            small
        ),
        Err(SymbolicError::NoteLimit { .. })
    ));
    let absent = PatternId::try_from(999_999).unwrap();
    assert!(
        matches!(analyze_pattern(&before, absent, limits()), Err(SymbolicError::PatternMissing(id)) if id == absent)
    );
}
