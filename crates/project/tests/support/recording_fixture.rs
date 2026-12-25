//! Deterministic source adversary for serial custody; not timing evidence.
#[path = "recording_context.rs"]
mod context;
pub use context::{context, limits, service};
use perty_core::MidiNote;
use perty_project::{authoring::recording::*, automation::SongTick, notes::NoteVelocity};

pub fn note(start: u64, end: u64) -> ProjectedRecordedNote {
    ProjectedRecordedNote {
        occurrence: RecordedOccurrence::new(
            RecordedSourceGeneration::try_new(1).unwrap(),
            RecordedOccurrenceOrdinal::try_new(start + 1).unwrap(),
        ),
        start: SongTick::new(start),
        end: SongTick::new(end),
        pitch: MidiNote::new(64).unwrap(),
        velocity: NoteVelocity::new(perty_project::sampling::UnitValue::try_from(0.5).unwrap()),
        onset_error: NativeFrameError::new(-1),
        release_error: NativeFrameError::new(2),
    }
}
pub enum Input {
    Seal,
    Fault,
    FailAtCut,
    ObservationFailure,
    ObservationHealthy,
    ObservationFailureAfterCut,
}
struct Capture {
    observation: BackendObservation<u64>,
    notes: Vec<ProjectedRecordedNote>,
    fail_cut: bool,
    observe_failure: bool,
    fail_observation_after_cut: bool,
}
#[derive(Default)]
pub struct Backend {
    captures: [Option<Capture>; 2],
}
impl Backend {
    fn capture(&self, index: usize) -> Result<&Capture, BackendError> {
        self.captures
            .get(index)
            .and_then(Option::as_ref)
            .ok_or_else(|| BackendError::Message("unknown take".into()))
    }
    fn capture_mut(&mut self, index: usize) -> Result<&mut Capture, BackendError> {
        self.captures
            .get_mut(index)
            .and_then(Option::as_mut)
            .ok_or_else(|| BackendError::Message("unknown take".into()))
    }
}
impl CaptureBackend for Backend {
    type Context = ArmContext;
    type Take = usize;
    type Quality = u64;
    type ArmInput = Vec<ProjectedRecordedNote>;
    type PreparedArm = Vec<ProjectedRecordedNote>;
    type Input = Input;
    type InputReceipt = ();
    type Reservation<'a> = &'a mut Self;
    fn base_bytes(&self) -> RecordingBytes {
        RecordingBytes::new(u64::try_from(size_of::<Self>()).unwrap())
    }
    fn has_active_capture(&self) -> bool {
        self.captures
            .iter()
            .flatten()
            .any(|c| c.observation.state == CaptureState::ArmedOrActive)
    }
    fn retained_count(&self) -> CaptureRowCount {
        CaptureRowCount::new(self.captures.iter().flatten().count())
    }

    fn prepare_arm(
        &self,
        context: &ArmContext,
        current: &perty_project::authoring::application::ApplicationRead,
        mut input: Self::ArmInput,
    ) -> Result<Self::PreparedArm, BackendError> {
        assert!(std::ptr::eq(
            current.snapshot().document(),
            context.base.document()
        ));
        assert_eq!(current.snapshot().revision(), context.base.revision());
        assert_eq!(current.runtime().editing(), context.base.revision());
        assert_eq!(
            current.runtime().session().instance(),
            context.base.revision().instance()
        );
        for (index, note) in input.iter_mut().enumerate() {
            note.occurrence = RecordedOccurrence::new(
                RecordedSourceGeneration::try_new(1).unwrap(),
                RecordedOccurrenceOrdinal::try_new(u64::try_from(index + 1).unwrap()).unwrap(),
            );
        }
        Ok(input)
    }
    fn arm_bytes(&self, notes: &Self::PreparedArm) -> RecordingBytes {
        RecordingBytes::new(
            u64::try_from(
                notes.capacity() * size_of::<ProjectedRecordedNote>() + size_of::<Capture>(),
            )
            .unwrap(),
        )
    }
    fn arm(&mut self, notes: Self::PreparedArm) -> Result<usize, BackendError> {
        if self.has_active_capture() {
            return Err(BackendError::Message("already armed".into()));
        }
        let id = self
            .captures
            .iter()
            .position(Option::is_none)
            .ok_or_else(|| BackendError::Message("raw capture rows full".into()))?;
        self.captures[id] = Some(Capture {
            notes,
            fail_cut: false,
            observe_failure: false,
            fail_observation_after_cut: false,
            observation: BackendObservation {
                state: CaptureState::ArmedOrActive,
                quality: Some(0),
                sources_quiescent: false,
                saturated: false,
            },
        });
        Ok(id)
    }
    fn consume(&mut self, take: usize, input: Input) -> Result<(), BackendError> {
        let c = self.capture_mut(take)?;
        match input {
            Input::Seal => {
                c.observation.state = CaptureState::Complete;
                c.observation.sources_quiescent = true;
            }
            Input::Fault => {
                c.observation.state = CaptureState::Interrupted;
                c.observation.quality = c.observation.quality.map(|q| q + 1);
            }
            Input::FailAtCut => c.fail_cut = true,
            Input::ObservationFailure => c.observe_failure = true,
            Input::ObservationHealthy => c.observe_failure = false,
            Input::ObservationFailureAfterCut => c.fail_observation_after_cut = true,
        }
        Ok(())
    }
    fn observe(&self, take: usize) -> Result<BackendObservation<u64>, BackendError> {
        if self.capture(take)?.observe_failure {
            return Err(BackendError::Message(
                "source observation temporarily unavailable".into(),
            ));
        }
        Ok(self.capture(take)?.observation)
    }
    fn project(
        &mut self,
        take: usize,
        limits: RecordingLimits,
    ) -> Result<OwnedNoteProjection, BackendError> {
        let notes = limits.projection_notes;
        let bytes = limits.projection_bytes;
        let c = self.capture(take)?;
        if c.notes.len() > notes.get()
            || u64::try_from(c.notes.len() * size_of::<ProjectedRecordedNote>()).unwrap()
                > bytes.as_u64()
        {
            return Err(BackendError::Message("projection limit".into()));
        }
        Ok(OwnedNoteProjection {
            notes: c.notes.clone(),
        })
    }
    fn reserve(
        &mut self,
        take: usize,
        expected: BackendObservation<u64>,
    ) -> Result<Self::Reservation<'_>, BackendError> {
        if self.capture(take)?.fail_cut {
            self.consume(take, Input::Fault)?;
            return Err(BackendError::Message(
                "finite fence found late source fault".into(),
            ));
        }
        if self.has_active_capture() || self.observe(take)? != expected {
            return Err(BackendError::Message("source changed".into()));
        }
        let capture = self.capture_mut(take)?;
        if capture.fail_observation_after_cut {
            capture.observe_failure = true;
        }
        Ok(self)
    }
    fn discard(
        &mut self,
        take: usize,
        expected: BackendObservation<u64>,
    ) -> Result<(), BackendError> {
        if self.has_active_capture()
            || self.observe(take)? != expected
            || !expected.sources_quiescent
        {
            return Err(BackendError::Message("source not quiescent".into()));
        }
        self.captures[take] = None;
        Ok(())
    }
}

pub fn owner() -> RecordingOwner<(), Backend> {
    RecordingOwner::new(service(8), Backend::default(), limits()).unwrap()
}
