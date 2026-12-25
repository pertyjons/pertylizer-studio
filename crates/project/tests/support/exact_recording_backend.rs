//! Actual finite exact-source recorder. Fixture IDs remain engine-local labels;
//! canonical authority comes exclusively from RecordingOwner's arm snapshot.
use perty_core::MidiNote;
use perty_engine::{
    host::ConnectionGeneration,
    profile::{CaptureLimits, CaptureLimitsInput, RecordingLimits as EngineLimits},
    quantities::{
        CapturePassCount, CaptureResultCount, CaptureSourceCount, EventCount, HeldNoteCount,
        PreparedBytes, ProjectionTickCount, SampleRate, TrackedInputNoteCount,
    },
    recording::{CaptureOutcome, CaptureQuality, TakeReservation, notes::*},
    tempo::{Bpm, MusicalTick, TempoChange, TempoMap},
    time::{FrameCount, PlanPosition, SampleTime, StreamAnchor, StreamEpoch, issue_epoch},
};
use perty_project::{
    authoring::{operations::NoteCommitMode, recording::*},
    automation::SongTick,
    notes::NoteVelocity,
    sampling::UnitValue,
    transport::TempoShape,
};

pub struct Backend {
    recorder: SimulatedNoteRecorder,
    epoch: StreamEpoch,
    source: ConnectionGeneration,
    end: Option<SampleTime>,
    quiescent: bool,
}
pub enum Input {
    Start,
    Midi { at: SampleTime, bytes: [u8; 3] },
    Finish,
}
fn checked<T, E: std::fmt::Display>(result: Result<T, E>) -> Result<T, BackendError> {
    result.map_err(|e| BackendError::Message(e.to_string()))
}
impl Backend {
    pub fn new() -> Self {
        let epoch = issue_epoch().unwrap();
        let limits = EngineLimits::new(
            HeldNoteCount::limit(8).unwrap(),
            EventCount::limit(64).unwrap(),
        )
        .unwrap()
        .with_capture(
            CaptureLimits::new(CaptureLimitsInput {
                max_tracked_input_notes: TrackedInputNoteCount::limit(16).unwrap(),
                max_capture_sources: CaptureSourceCount::limit(1).unwrap(),
                max_capture_passes: CapturePassCount::limit(1).unwrap(),
                max_pending_capture_results: CaptureResultCount::limit(2).unwrap(),
                max_capture_bytes: PreparedBytes::limit(1_048_576).unwrap(),
                max_audio_capture_frames: FrameCount::new(1),
                max_projection_ticks: ProjectionTickCount::limit(4096).unwrap(),
                capture_lateness_allowance: FrameCount::ZERO,
            })
            .unwrap(),
        )
        .unwrap();
        let mut recorder = SimulatedNoteRecorder::prepare_fixture(epoch, limits).unwrap();
        let source = recorder
            .bind_fixture_source(Some(ControllerSnapshot::neutral()))
            .unwrap();
        Self {
            recorder,
            epoch,
            source,
            end: None,
            quiescent: false,
        }
    }
}
impl CaptureBackend for Backend {
    type Context = ArmContext;
    type Take = TakeReservation;
    type Quality = CaptureQuality;
    type ArmInput = ();
    type PreparedArm = NoteArmContext;
    type Input = Input;
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;
    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(
            self.recorder.bytes_reserved().get() + u64::try_from(size_of::<Self>()).unwrap(),
        )
    }
    fn has_active_capture(&self) -> bool {
        self.recorder.is_active()
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(self.recorder.retained_results().count())
    }
    fn prepare_arm(
        &self,
        context: &ArmContext,
        _: &perty_project::authoring::application::ApplicationRead,
        (): (),
    ) -> Result<NoteArmContext, BackendError> {
        if self.end.is_some() {
            return Err(BackendError::Message(
                "this witness admits one exact capture".into(),
            ));
        }
        let transport = &context.base.document().data().transport;
        let changes = transport
            .tempo_changes
            .iter()
            .map(|change| {
                let tick = MusicalTick::new(change.at.as_u64());
                let bpm = checked(Bpm::new(change.bpm.as_f64()))?;
                Ok(match change.shape {
                    TempoShape::Step => TempoChange::step(tick, bpm),
                    TempoShape::LinearPeriod => TempoChange::ramp(tick, bpm),
                })
            })
            .collect::<Result<Vec<_>, BackendError>>()?;
        checked(NoteArmContext::prepare(NoteArmInput {
            // These labels deliberately do not encode a canonical target/revision.
            target: checked(FixtureTargetId::new(1))?,
            expected_revision: FixtureRevision::new(0),
            interval: checked(MusicalInterval::new(
                MusicalTick::new(context.source.start().as_u64()),
                MusicalTick::new(context.source.end().as_u64()),
            ))?,
            mode: match context.mode {
                NoteCommitMode::Overdub => CaptureMode::Overdub,
                NoteCommitMode::Replace => CaptureMode::Replace,
            },
            quantization: CaptureQuantization::Off,
            epoch: self.epoch,
            anchor: StreamAnchor::new(SampleTime::ZERO, PlanPosition::ZERO),
            tempo: checked(TempoMap::new(
                checked(Bpm::new(transport.default_tempo.as_f64()))?,
                &changes,
                checked(SampleRate::new(48_000.0))?,
            ))?,
        }))
    }
    fn arm_bytes(&self, _: &NoteArmContext) -> RecordingBytes {
        // Charge the full native raw/map/projection allowance, including its
        // temporary borrowed projection while converting to the owned view.
        RecordingBytes::new(1_048_576)
    }
    fn arm(&mut self, context: NoteArmContext) -> Result<TakeReservation, BackendError> {
        let window = context.window();
        let sequence = checked(self.recorder.source_sequence(self.source))?;
        // Validate the source fence before admitting a capture. No accepted arm
        // is hidden behind a later fallible start call; Start enters via consume.
        checked(
            self.recorder
                .fence(self.source, self.epoch, window.start(), sequence),
        )?;
        let take = checked(self.recorder.arm(context, &[self.source]))?;
        self.end = Some(window.end());
        Ok(take)
    }
    fn consume(&mut self, take: TakeReservation, input: Input) -> Result<(), BackendError> {
        match input {
            Input::Start => checked(self.recorder.start(take))?,
            Input::Midi { at, bytes } => {
                let stamp = checked(CaptureStamp::exact_fixture(self.epoch, at, at))?;
                let receipt = checked(self.recorder.publish(
                    self.source,
                    stamp,
                    checked(Midi1Input::from_bytes(bytes))?,
                    AuditionTrace::NotOffered,
                ))?;
                if matches!(
                    receipt.capture,
                    CaptureDisposition::Late | CaptureDisposition::Stopped(_)
                ) {
                    return Err(BackendError::Message(
                        "exact source publication refused".into(),
                    ));
                }
            }
            Input::Finish => {
                let end = self
                    .end
                    .ok_or_else(|| BackendError::Message("no arm window".into()))?;
                let sequence = checked(self.recorder.source_sequence(self.source))?;
                checked(self.recorder.fence(self.source, self.epoch, end, sequence))?;
                checked(self.recorder.quiesce(self.source, self.epoch, end))?;
                self.quiescent = true;
            }
        }
        Ok(())
    }
    fn observe(
        &self,
        take: TakeReservation,
    ) -> Result<BackendObservation<CaptureQuality>, BackendError> {
        if self.recorder.is_active() {
            return Ok(BackendObservation {
                state: CaptureState::ArmedOrActive,
                quality: None,
                sources_quiescent: false,
                saturated: false,
            });
        }
        let raw = checked(self.recorder.result(take))?;
        Ok(BackendObservation {
            state: match raw.effective_outcome() {
                CaptureOutcome::Complete => CaptureState::Complete,
                CaptureOutcome::Partial => CaptureState::Partial,
                CaptureOutcome::Interrupted => CaptureState::Interrupted,
            },
            quality: Some(raw.quality()),
            sources_quiescent: self.quiescent,
            saturated: raw.quality().late_count().saturated(),
        })
    }
    fn project(
        &mut self,
        take: TakeReservation,
        limits: RecordingLimits,
    ) -> Result<OwnedNoteProjection, BackendError> {
        let notes = limits.projection_notes;
        let bytes = limits.projection_bytes;
        let native = checked(self.recorder.project_notes(take))?;
        let count = native.notes().len();
        if count > notes.get()
            || u64::try_from(count * size_of::<ProjectedRecordedNote>()).unwrap() > bytes.as_u64()
        {
            return Err(BackendError::Message("owned projection entitlement".into()));
        }
        let notes = native
            .notes()
            .iter()
            .map(|note| {
                Ok(ProjectedRecordedNote {
                    occurrence: RecordedOccurrence::new(
                        checked(RecordedSourceGeneration::try_new(
                            note.occurrence().source().as_u64(),
                        ))?,
                        checked(RecordedOccurrenceOrdinal::try_new(
                            note.occurrence().serial(),
                        ))?,
                    ),
                    start: SongTick::new(note.onset().tick().as_u64()),
                    end: SongTick::new(note.release().tick().as_u64()),
                    pitch: checked(MidiNote::new(note.key().as_u8()))?,
                    velocity: NoteVelocity::new(checked(UnitValue::try_from(
                        note.velocity().as_f32(),
                    ))?),
                    onset_error: NativeFrameError::new(note.onset().error().as_i64()),
                    release_error: NativeFrameError::new(note.release().error().as_i64()),
                })
            })
            .collect::<Result<Vec<_>, BackendError>>()?;
        Ok(OwnedNoteProjection { notes })
    }
    fn reserve(
        &mut self,
        take: TakeReservation,
        expected: BackendObservation<CaptureQuality>,
    ) -> Result<Self::Reservation<'_>, BackendError> {
        // Delivery is serial and Finish consumed its complete finite source
        // fence. Quiescence prevents another record crossing this borrowed cut.
        if self.has_active_capture() || !self.quiescent || self.observe(take)? != expected {
            return Err(BackendError::Message(
                "exact source reservation changed".into(),
            ));
        }
        Ok(self)
    }
    fn discard(
        &mut self,
        take: TakeReservation,
        expected: BackendObservation<CaptureQuality>,
    ) -> Result<(), BackendError> {
        if self.has_active_capture() || !self.quiescent || self.observe(take)? != expected {
            return Err(BackendError::Message("unresolved exact source".into()));
        }
        checked(
            self.recorder.discard(
                take,
                expected
                    .quality
                    .ok_or_else(|| BackendError::Message("quality missing".into()))?,
            ),
        )
    }
}
