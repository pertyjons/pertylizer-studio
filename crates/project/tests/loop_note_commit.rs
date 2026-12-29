//! Multi-pass loop note selection, carry-in/carry-out policy, preview, and TAKE-INV-005
//! atomic commit custody tests (default features, no engine rehearsal feature required).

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

struct LoopFixtureBackend {
    projection: OwnedLoopNoteProjection,
    state: CaptureState,
    quiescent: bool,
    retained: usize,
    active: bool,
}

impl LoopFixtureBackend {
    fn new(projection: OwnedLoopNoteProjection) -> Self {
        Self {
            projection,
            state: CaptureState::ArmedOrActive,
            quiescent: false,
            retained: 0,
            active: false,
        }
    }
}

enum LoopFixtureInput {
    Finish(CaptureState),
}

impl CaptureBackend for LoopFixtureBackend {
    type Context = LoopNoteArmContext;
    type Take = u64;
    type Quality = u64;
    type ArmInput = ();
    type PreparedArm = ();
    type Input = LoopFixtureInput;
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;

    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(1024)
    }

    fn has_active_capture(&self) -> bool {
        self.active
    }

    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(self.retained)
    }

    fn prepare_arm(
        &self,
        _context: &LoopNoteArmContext,
        _current: &perty_project::authoring::application::ApplicationRead,
        (): (),
    ) -> Result<(), BackendError> {
        Ok(())
    }

    fn arm_bytes(&self, (): &()) -> RecordingBytes {
        RecordingBytes::new(4096)
    }

    fn arm(&mut self, (): ()) -> Result<u64, BackendError> {
        self.active = true;
        self.retained += 1;
        self.state = CaptureState::ArmedOrActive;
        Ok(1)
    }

    fn consume(&mut self, _take: u64, input: LoopFixtureInput) -> Result<(), BackendError> {
        match input {
            LoopFixtureInput::Finish(state) => {
                self.active = false;
                self.state = state;
                self.quiescent = true;
            }
        }
        Ok(())
    }

    fn observe(&self, _take: u64) -> Result<BackendObservation<u64>, BackendError> {
        Ok(BackendObservation {
            state: self.state,
            quality: (self.state != CaptureState::ArmedOrActive).then_some(1),
            sources_quiescent: self.quiescent,
            saturated: false,
        })
    }

    fn project(
        &mut self,
        _take: u64,
        _limits: RecordingLimits,
    ) -> Result<OwnedLoopNoteProjection, BackendError> {
        Ok(self.projection.clone())
    }

    fn reserve(
        &mut self,
        take: u64,
        expected: BackendObservation<u64>,
    ) -> Result<&mut Self, BackendError> {
        if self.active || !self.quiescent || self.observe(take)? != expected {
            return Err(BackendError::State("loop capture reservation mismatch"));
        }
        Ok(self)
    }

    fn discard(
        &mut self,
        take: u64,
        expected: BackendObservation<u64>,
    ) -> Result<(), BackendError> {
        if self.active || !self.quiescent || self.observe(take)? != expected {
            return Err(BackendError::State("loop capture discard mismatch"));
        }
        self.retained = self.retained.saturating_sub(1);
        Ok(())
    }
}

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
        destination: NoteDestination {
            origin: ClipTick::new(0),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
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
                onset_error: NativeFrameError::new(-2),
                release_error: NativeFrameError::new(0),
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
                onset_error: NativeFrameError::new(0),
                release_error: NativeFrameError::new(0),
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
                onset_error: NativeFrameError::new(0),
                release_error: NativeFrameError::new(3),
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
                onset_error: NativeFrameError::new(1),
                release_error: NativeFrameError::new(-1),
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

    let preview = preview_loop_commit(&draft, &projection, fixture::limits()).unwrap();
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
    assert!(!joined.trimmed_carry_out);
    assert!(joined.overhangs_window);
    assert_eq!(joined.onset_error, NativeFrameError::new(-2));
    assert_eq!(joined.release_error, NativeFrameError::new(3));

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
    let err = preview_loop_commit(&draft_mid, &projection, fixture::limits()).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));

    // Selecting non-contiguous {10, 12} has an isolated carry-in in pass 12.
    let draft_gap = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(12)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    let err = preview_loop_commit(&draft_gap, &projection, fixture::limits()).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));
}

#[test]
fn carry_out_refuses_by_default_and_trims_with_visible_synthetic_closure_when_opted_in() {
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
    let err = preview_loop_commit(&refuse_draft, &projection, fixture::limits()).unwrap_err();
    assert!(matches!(
        err,
        RecordingError::Projection { occurrence, .. } if occurrence == occ(1)
    ));

    // Opting in to TrimToSelection trims occ 1 at pass 11's end (duration = 240 + 960 = 1200).
    let trim_draft = arm.draft(sel, CarryOutPolicy::TrimToSelection);
    let preview = preview_loop_commit(&trim_draft, &projection, fixture::limits()).unwrap();
    assert_eq!(preview.carry_out_trims.len(), 1);
    assert_eq!(preview.carry_out_trims[0].occurrence, occ(1));
    assert_eq!(preview.carry_out_trims[0].start_pass, pass(10));
    assert_eq!(preview.carry_out_trims[0].trimmed_at_pass, pass(11));
    assert_eq!(preview.carry_out_trims[0].trimmed_end, SongTick::new(960));
    assert_eq!(
        preview.carry_out_trims[0].closure,
        CarryOutTrimClosure::SyntheticSelectionEnd
    );
    assert_eq!(
        preview.inserted_notes[0].draft.duration,
        TickSpan::new(1200)
    );
    assert!(preview.inserted_notes[0].trimmed_carry_out);
    assert_eq!(
        preview.inserted_notes[0].ending,
        PreviewLoopNoteEnding::TrimmedCarryOut(CarryOutTrimClosure::SyntheticSelectionEnd)
    );
    assert_eq!(
        preview.inserted_notes[1].ending,
        PreviewLoopNoteEnding::KeyRelease
    );
}

#[test]
fn synthetic_capture_closure_is_surfaced_in_loop_commit_preview() {
    let service = fixture::service::<()>(8);
    let snapshot = service.read().snapshot().clone();
    let arm = loop_arm_context(
        snapshot,
        NoteCommitMode::Overdub,
        RecordingQuantization::Off,
    );
    let projection = OwnedLoopNoteProjection {
        passes: vec![pass(1)],
        segments: vec![ProjectedLoopSegment {
            pass: pass(1),
            occurrence: occ(1),
            start: SongTick::new(120),
            end: SongTick::new(960),
            pitch: MidiNote::new(60).unwrap(),
            velocity: vel(0.8),
            onset_error: NativeFrameError::new(0),
            release_error: NativeFrameError::new(0),
            attack: true,
            continues: false,
            ending: LoopSegmentEnding::SyntheticClosure {
                key_held: true,
                pedal_held: Some(false),
            },
        }],
        controllers: false,
    };
    let draft = arm.draft(
        LoopPassSelection::try_new(vec![pass(1)]).unwrap(),
        CarryOutPolicy::Refuse,
    );
    let preview = preview_loop_commit(&draft, &projection, fixture::limits()).unwrap();
    assert_eq!(preview.inserted_notes.len(), 1);
    assert_eq!(
        preview.inserted_notes[0].ending,
        PreviewLoopNoteEnding::SyntheticCaptureClosure {
            key_held: true,
            pedal_held: Some(false),
        }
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
    let preview = preview_loop_commit(&draft, &projection, fixture::limits()).unwrap();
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
        destination: NoteDestination {
            origin: ClipTick::new(240),
            evidence: MappingEvidence::ExplicitPatternOrigin,
        },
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
            onset_error: NativeFrameError::new(0),
            release_error: NativeFrameError::new(0),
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
    let preview = preview_loop_commit(&draft, &projection, fixture::limits()).unwrap();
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
fn recording_owner_enforces_take_inv_005_preview_conflict_retry_replay_and_undo() {
    let mut owner = RecordingOwner::new(
        fixture::service::<()>(16),
        LoopFixtureBackend::new(three_pass_projection()),
        fixture::limits(),
    )
    .unwrap();

    let arm_snapshot = owner.read().snapshot().clone();
    let pattern_id = arm_snapshot.document().data().patterns[0].id;
    let arm = loop_arm_context(
        arm_snapshot.clone(),
        NoteCommitMode::Overdub,
        RecordingQuantization::Off,
    );
    let attempt1 = owner.arm(arm.clone(), ()).unwrap();

    // Partial take cannot preview or commit.
    owner
        .input(
            attempt1.capture(),
            LoopFixtureInput::Finish(CaptureState::Partial),
        )
        .unwrap();
    assert!(matches!(
        owner.project_for_preview(attempt1.capture()),
        Err(RecordingError::Unresolved)
    ));

    // Seal as Complete; preview works off-thread without mutating custody or history.
    owner
        .input(
            attempt1.capture(),
            LoopFixtureInput::Finish(CaptureState::Complete),
        )
        .unwrap();
    let preview_projection = owner.project_for_preview(attempt1.capture()).unwrap();
    let draft1 = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(11), pass(12)]).unwrap(),
        CarryOutPolicy::Refuse,
    );
    let preview = preview_loop_commit(&draft1, &preview_projection, fixture::limits()).unwrap();
    assert_eq!(preview.inserted_notes.len(), 2);

    // Concurrent project edit causes revision conflict on attempt 1 -> take is RETAINED!
    let concurrent_edit = AtomicEdit::single(ProjectOperation::AddNote {
        pattern: PatternTarget::Existing(pattern_id),
        draft: note_draft(480, 60, 72, 0.6),
    });
    assert_eq!(
        owner
            .edit(arm_snapshot.revision().expected(), concurrent_edit)
            .unwrap()
            .operation()
            .effect(),
        OperationEffect::Complete
    );
    let post_conflict_snapshot = owner.read().snapshot().clone();

    let reply1 = owner.commit(&attempt1, draft1).unwrap();
    assert_eq!(reply1.historical.effect(), OperationEffect::None);
    let binding1 = reply1.binding.clone();
    owner.acknowledge_result(&binding1).unwrap();

    // Retry CANNOT rewrite armed mode or quantization!
    let next_attempt = attempt1.successor().unwrap();
    let mut bad_retry = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(11)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    bad_retry.base = post_conflict_snapshot.clone();
    bad_retry.mode = NoteCommitMode::Replace;
    assert!(matches!(
        owner.install_successor(&binding1, next_attempt.clone(), bad_retry),
        Err(RecordingError::Intent(_))
    ));

    // Valid retry updates base snapshot AND changes pass selection / carry-out trim cleanly!
    let mut good_retry = arm.draft(
        LoopPassSelection::try_new(vec![pass(10), pass(11)]).unwrap(),
        CarryOutPolicy::TrimToSelection,
    );
    good_retry.base = post_conflict_snapshot;
    let attempt2 = owner
        .install_successor(&binding1, next_attempt, good_retry.clone())
        .unwrap();

    let reply2 = owner.commit(&attempt2, good_retry.clone()).unwrap();
    assert_eq!(reply2.historical.effect(), OperationEffect::Complete);
    let binding2 = reply2.binding.clone();
    let history_len_after_commit = owner.history().len();
    let note_count_after_commit = owner.read().snapshot().document().data().patterns[0]
        .notes
        .len();
    // Original fixture note (1) + concurrent note (1) + joined trimmed occ 1 + occ 2 = 4 notes.
    assert_eq!(note_count_after_commit, 4);

    // Uncertain acknowledgement replay with the same attempt inserts EXACTLY ONCE!
    let replay = owner.commit(&attempt2, good_retry).unwrap();
    assert_eq!(replay.binding, binding2);
    let quality_ver = replay.quality.version;
    assert_eq!(owner.history().len(), history_len_after_commit);
    assert_eq!(
        owner.read().snapshot().document().data().patterns[0]
            .notes
            .len(),
        note_count_after_commit
    );

    // Acknowledge, dispose, close owner, and verify project undo reverses ONLY the atomic commit.
    owner.acknowledge_result(&binding2).unwrap();
    owner
        .acknowledge_quality(attempt2.capture(), quality_ver)
        .unwrap();
    owner
        .dispose(&attempt2.capture().disposal_identity())
        .unwrap();
    let RecordingClose::Closed {
        mut application, ..
    } = owner.close()
    else {
        panic!("owner should close cleanly after disposal");
    };
    let rev = application.read().snapshot().revision().expected();
    let prepared_undo = application
        .prepare_history(rev, HistoryDirection::Undo)
        .unwrap();
    let ApplicationReservation::Ready(reserved) = application.reserve(prepared_undo) else {
        panic!("undo reservation should be ready");
    };
    let (undo_op, _) = reserved.publish().into_parts();
    assert_eq!(undo_op.effect(), OperationEffect::Complete);
    // Only the 2 loop-committed notes were undone; original + concurrent edit remain intact!
    assert_eq!(
        application.read().snapshot().document().data().patterns[0]
            .notes
            .len(),
        2
    );
}
