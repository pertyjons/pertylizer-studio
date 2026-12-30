//! Multi-pass loop note selection, carry-in/carry-out policy, preview, and TAKE-INV-005
//! atomic commit custody tests.

#[allow(dead_code)]
#[path = "support/recording_context.rs"]
mod fixture;

use perty_core::MidiNote;
use perty_project::{
    authoring::{
        application::ApplicationReservation,
        operations::{
            AtomicEdit, HistoryDirection, NoteCommitMode, NoteDraft, OperationEffect,
            PatternTarget, ProjectOperation,
        },
        recording::*,
    },
    automation::SongTick,
    notes::{ClipTick, NoteVelocity, TickSpan},
    sampling::UnitValue,
};

fn pass(id: u64) -> RecordedPassId {
    RecordedPassId::try_new(id).unwrap()
}

fn occ(ordinal: u64) -> RecordedOccurrence {
    RecordedOccurrence::new(
        RecordedSourceGeneration::try_new(1).unwrap(),
        RecordedOccurrenceOrdinal::try_new(ordinal).unwrap(),
    )
}

fn note_draft(start: u64, duration: u64, pitch: u8, velocity: f32) -> NoteDraft {
    NoteDraft {
        start: ClipTick::new(start),
        duration: Some(TickSpan::new(duration)),
        pitch: MidiNote::new(pitch).unwrap(),
        velocity: vel(velocity),
        legato: false,
        glide: None,
        expression: None,
        ornament: None,
        note_graph: None,
    }
}

fn vel(v: f32) -> NoteVelocity {
    NoteVelocity::new(UnitValue::try_from(v).unwrap())
}

fn loop_arm_context(
    base: perty_project::authoring::revision::ProjectSnapshot,
    mode: NoteCommitMode,
    quantization: RecordingQuantization,
) -> LoopNoteArmContext {
    let pattern = base.document().data().patterns[0].id;
    LoopNoteArmContext {
        base,
        pattern,
        source: SourceInterval::new(SongTick::new(0), SongTick::new(960)).unwrap(),
        destination: ClipTick::new(0),
        mode,
        quantization,
        max_passes: RecordedPassCount::try_new(8).unwrap(),
    }
}

fn three_pass_projection() -> OwnedLoopNoteProjection {
    // Pass 10 -> 11 -> 12 (non-1-based IDs prove contiguity uses pass order, not vector index):
    // - occ 1: starts in pass 10 at tick 720, carries through pass 11 [0, 960), ends in pass 12 at tick 240.
    //   Total unrolled duration = (960 - 720) + 960 + 240 = 1440 ticks!
    // - occ 2: completely inside pass 11 [120, 360).
    OwnedLoopNoteProjection {
        passes: vec![pass(10), pass(11), pass(12)],
        segments: vec![
            ProjectedLoopSegment {
                pass: pass(10),
                occurrence: occ(1),
                start: SongTick::new(720),
                end: SongTick::new(960),
                pitch: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
                attack: true,
                continues: true,
                ending: LoopSegmentEnding::LoopContinuation,
            },
            ProjectedLoopSegment {
                pass: pass(11),
                occurrence: occ(1),
                start: SongTick::new(0),
                end: SongTick::new(960),
                pitch: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
                attack: false,
                continues: true,
                ending: LoopSegmentEnding::LoopContinuation,
            },
            ProjectedLoopSegment {
                pass: pass(12),
                occurrence: occ(1),
                start: SongTick::new(0),
                end: SongTick::new(240),
                pitch: MidiNote::new(60).unwrap(),
                velocity: vel(0.8),
                attack: false,
                continues: false,
                ending: LoopSegmentEnding::KeyRelease,
            },
            ProjectedLoopSegment {
                pass: pass(11),
                occurrence: occ(2),
                start: SongTick::new(120),
                end: SongTick::new(360),
                pitch: MidiNote::new(64).unwrap(),
                velocity: vel(0.9),
                attack: true,
                continues: false,
                ending: LoopSegmentEnding::KeyRelease,
            },
        ],
        controllers: false,
    }
}

#[test]
fn contiguous_multi_pass_joins_into_single_note_without_duplicate_attack() {
    let service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    let arm = loop_arm_context(
        snapshot,
        NoteCommitMode::Overdub,
        RecordingQuantization::Off,
    );
    let projection = three_pass_projection();
    let selection = LoopPassSelection::try_new(vec![pass(10), pass(11), pass(12)]).unwrap();
    let draft = arm.draft(selection, CarryOutPolicy::Refuse);

    let preview = preview_loop_commit(&draft, &projection).unwrap();
    assert!(preview.carry_out_trims.is_empty());
    assert!(preview.replaced_notes.is_empty());
    assert_eq!(preview.inserted_notes.len(), 2);

    // Joined occurrence 1: ONE note starting at 720 with unrolled duration 1440 (overhangs 960).
    let joined = &preview.inserted_notes[0];
    assert_eq!(joined.occurrence, occ(1));
    assert_eq!(joined.start_pass, pass(10));
    assert_eq!(joined.end_pass, pass(12));
    assert_eq!(joined.draft.start, ClipTick::new(720));
    assert_eq!(joined.draft.duration, TickSpan::new(1440));
    assert!(joined.overhangs_window);

    // Occurrence 2 inside pass 11.
    let single = &preview.inserted_notes[1];
    assert_eq!(single.occurrence, occ(2));
    assert_eq!(single.start_pass, pass(11));
    assert_eq!(single.end_pass, pass(11));
    assert_eq!(single.draft.start, ClipTick::new(120));
    assert_eq!(single.draft.duration, TickSpan::new(240));
    assert!(!single.overhangs_window);
}

#[test]
fn isolated_carry_in_and_gapped_selection_refuse() {
    let service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    let arm = loop_arm_context(
        snapshot,
        NoteCommitMode::Overdub,
        RecordingQuantization::Off,
    );
    let projection = three_pass_projection();

    // Selecting only pass 11 has an isolated carry-in for occ 1.
    let draft_mid = arm.draft(
        LoopPassSelection::try_new(vec![pass(11)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    let err = preview_loop_commit(&draft_mid, &projection).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));

    // Selecting non-contiguous {10, 12} has an isolated carry-in in pass 12.
    let draft_gap = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(12)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    let err = preview_loop_commit(&draft_gap, &projection).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));
}

#[test]
fn carry_out_refuses_by_default_and_trims_when_opted_in() {
    let service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    let arm = loop_arm_context(
        snapshot,
        NoteCommitMode::Overdub,
        RecordingQuantization::Off,
    );
    let projection = three_pass_projection();

    // Selecting passes {10, 11} leaves occ 1 carrying out into unselected pass 12.
    let sel = LoopPassSelection::try_new(vec![pass(10), pass(11)]).unwrap();
    let refuse_draft = arm.draft(sel.clone(), CarryOutPolicy::Refuse);
    let err = preview_loop_commit(&refuse_draft, &projection).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));

    // Opting in to TrimToSelection trims occ 1 at pass 11's end (duration = 240 + 960 = 1200).
    let trim_draft = arm.draft(sel, CarryOutPolicy::TrimToSelection);
    let preview = preview_loop_commit(&trim_draft, &projection).unwrap();
    assert_eq!(preview.carry_out_trims.len(), 1);
    assert_eq!(preview.carry_out_trims[0].occurrence, occ(1));
    assert_eq!(preview.carry_out_trims[0].start_pass, pass(10));
    assert_eq!(preview.carry_out_trims[0].trimmed_at_pass, pass(11));
    assert_eq!(preview.carry_out_trims[0].trimmed_end, SongTick::new(960));
    assert_eq!(
        preview.inserted_notes[0].draft.duration,
        TickSpan::new(1200)
    );
}

#[test]
fn quantization_snaps_joined_onset_earlier_on_tie_and_preserves_unrolled_duration() {
    let service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    // Grid = 120 ticks. Midpoint between 600 and 720 is 660 -> must snap EARLIER to 600.
    let arm = loop_arm_context(
        snapshot,
        NoteCommitMode::Overdub,
        RecordingQuantization::Grid(TickSpan::new(120)),
    );
    let mut projection = three_pass_projection();
    projection.segments[0].start = SongTick::new(660); // segment 1 len = 300, total = 300 + 960 + 240 = 1500
    let sel = LoopPassSelection::try_new(vec![pass(10), pass(11), pass(12)]).unwrap();
    let draft = arm.draft(sel, CarryOutPolicy::Refuse);
    let preview = preview_loop_commit(&draft, &projection).unwrap();
    let joined = &preview.inserted_notes[0];
    assert_eq!(joined.draft.start, ClipTick::new(600));
    assert_eq!(joined.draft.duration, TickSpan::new(1500));
}

#[test]
fn replace_mode_only_removes_notes_starting_inside_half_open_window() {
    let mut service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    let pattern_id = snapshot.document().data().patterns[0].id;
    // Fixture already has a note at start=0. Add a note starting inside [240, 720) and one at 720.
    let edit = AtomicEdit::new(vec![
        ProjectOperation::AddNote {
            pattern: PatternTarget::Existing(pattern_id),
            draft: note_draft(300, 100, 62, 0.7),
        },
        ProjectOperation::AddNote {
            pattern: PatternTarget::Existing(pattern_id),
            draft: note_draft(720, 100, 67, 0.7),
        },
    ]);
    assert_eq!(
        service
            .execute(snapshot.revision().expected(), edit)
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let base = service.read().snapshot().clone();
    let arm = LoopNoteArmContext {
        base: base.clone(),
        pattern: pattern_id,
        source: SourceInterval::new(SongTick::new(240), SongTick::new(720)).unwrap(),
        destination: ClipTick::new(240),
        mode: NoteCommitMode::Replace,
        quantization: RecordingQuantization::Off,
        max_passes: RecordedPassCount::try_new(4).unwrap(),
    };
    let projection = OwnedLoopNoteProjection {
        passes: vec![pass(1)],
        segments: vec![ProjectedLoopSegment {
            pass: pass(1),
            occurrence: occ(1),
            start: SongTick::new(240),
            end: SongTick::new(480),
            pitch: MidiNote::new(65).unwrap(),
            velocity: vel(0.85),
            attack: true,
            continues: false,
            ending: LoopSegmentEnding::KeyRelease,
        }],
        controllers: false,
    };
    let draft = arm.draft(
        LoopPassSelection::try_new(vec![pass(1)]).unwrap(),
        CarryOutPolicy::Refuse,
    );
    let preview = preview_loop_commit(&draft, &projection).unwrap();
    // Only the note at tick 300 starts in [240, 720); the note at 0 and the note at 720 remain untouched!
    assert_eq!(preview.replaced_notes.len(), 1);
    let replaced_id = preview.replaced_notes[0];
    let replaced_note = base.document().data().patterns[0]
        .notes
        .iter()
        .find(|n| n.id == replaced_id)
        .unwrap();
    assert_eq!(replaced_note.start, ClipTick::new(300));
}

#[test]
fn a_take_goes_into_a_changed_project_as_one_step() {
    let mut service = fixture::service::<()>(16);
    let armed = service.read().snapshot().clone();
    let pattern = armed.document().data().patterns[0].id;
    let arm = loop_arm_context(armed, NoteCommitMode::Overdub, RecordingQuantization::Off);
    let mut draft = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(11)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    let count = |snapshot: &perty_project::authoring::revision::ProjectSnapshot| {
        snapshot.document().data().patterns[0].notes.len()
    };
    let edit = AtomicEdit::single(ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern),
        draft: note_draft(480, 60, 72, 0.6),
    });
    let edited = service
        .execute(arm.base.revision().expected(), edit)
        .unwrap();
    assert_eq!(edited.operation().effect(), OperationEffect::Complete);
    draft.base = service.read().snapshot().clone();
    let preview = preview_loop_commit(&draft, &three_pass_projection()).unwrap();
    assert_eq!(preview.inserted_notes.len(), 2);
    let applied = service
        .execute(draft.base.revision().expected(), preview.into_edit())
        .unwrap();
    assert_eq!(applied.operation().effect(), OperationEffect::Complete);
    let after = service.read().snapshot().clone();
    assert_eq!(count(&after), count(&draft.base) + 2);
    let undo = service
        .prepare_history(after.revision().expected(), HistoryDirection::Undo)
        .unwrap();
    let ApplicationReservation::Ready(undo) = service.reserve(undo) else {
        panic!("undo");
    };
    let (undone, _) = undo.publish().into_parts();
    assert_eq!(undone.effect(), OperationEffect::Complete);
    assert_eq!(
        service.read().snapshot().document().data().patterns,
        draft.base.document().data().patterns
    );
}
