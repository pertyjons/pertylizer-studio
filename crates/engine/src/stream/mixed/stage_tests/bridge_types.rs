//! Bridge refusals, results and raw backends.
use super::*;

/// One source's raw admission with the release link read before its cell can
/// be reaped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RawHandoff {
    pub(super) source: Source,
    pub(super) raw: InputEventId,
    pub(super) link: Option<InputEventId>,
    pub(super) original: Midi1Input,
    pub(super) at: SampleTime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LaneRefusal {
    Link(InputError),
    Stage(StageRefusal),
    UnmatchedRelease,
    UnstagedOnset,
    UnstagedPedal { down_raw: InputEventId },
}

/// Raw and mixed dispositions stay separate: a raw refusal never reaches the
/// stage, while a lane refusal retains the raw admission it follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BridgeRefused {
    Raw {
        source: Source,
        original: Midi1Input,
        at: SampleTime,
        error: InputError,
    },
    Lane {
        handoff: RawHandoff,
        reason: LaneRefusal,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MixedDisposition {
    /// The actual audio-side result for this staged packet's request. A release
    /// names its onset's handle, so a refused onset's release is offered too and
    /// retired against the onset's tombstone.
    Result(MixedIngressOutcome),
}

/// A private split decision at a selected stage head. The bridge removes its
/// handoff copy and returns it here; the tombstone keeps only its raw ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SplitDisposition {
    Onset {
        reason: MixedOnsetSubmitError,
    },
    KeyUpAfterOnset {
        onset_raw: InputEventId,
        reason: MixedOnsetSubmitError,
    },
    PedalDown {
        reason: MixedPedalSubmitError,
    },
    RepeatedPedalDown {
        down_raw: InputEventId,
    },
    PedalLiftAfterDown {
        down_raw: InputEventId,
    },
}

#[derive(Debug, PartialEq)]
pub(super) struct SplitRefusal {
    pub(super) handoff: RawHandoff,
    pub(super) occurrence: Occurrence,
    pub(super) disposition: SplitDisposition,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct RefusedOnsetTombstone {
    pub(super) source: Source,
    pub(super) occurrence: Occurrence,
    pub(super) onset_raw: InputEventId,
    pub(super) reason: MixedOnsetSubmitError,
}

#[derive(Debug, PartialEq)]
pub(super) enum OnsetDecision {
    Admitted(CombinedResult),
    Refused(SplitRefusal),
}

#[derive(Debug, PartialEq)]
pub(super) enum PedalDecision {
    Admitted(PedalCombinedResult),
    Refused(SplitRefusal),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SplitPedalLatch {
    pub(super) source: Source,
    pub(super) channel: MidiChannel,
    pub(super) occurrence: Occurrence,
    pub(super) down_raw: InputEventId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CombinedResult {
    pub(super) handoff: RawHandoff,
    pub(super) occurrence: Occurrence,
    /// The merger-minted handle the request named.
    pub(super) handle: LiveOccurrenceId,
    pub(super) disposition: MixedDisposition,
}

#[derive(Debug, PartialEq)]
pub(super) struct PedalCombinedResult {
    pub(super) handoff: RawHandoff,
    pub(super) occurrence: Occurrence,
    pub(super) paired_down_raw: Option<InputEventId>,
    /// `None` means the selected edge was redundant at the mixed owner.
    pub(super) outcome: Option<MixedIngressOutcome>,
}

#[derive(Debug, PartialEq)]
pub(super) struct BendCombinedResult {
    pub(super) handoff: RawHandoff,
    pub(super) occurrence: Occurrence,
    pub(super) outcome: MixedIngressOutcome,
}

impl CombinedResult {
    /// Both consumers accepted: raw admission produced `handoff`, and the
    /// audio-side mixed result for the same staged occurrence is positive.
    pub(super) fn accepted(&self) -> bool {
        matches!(
            self.disposition,
            MixedDisposition::Result(
                MixedIngressOutcome::Onset(Ok(_))
                    | MixedIngressOutcome::Release(Ok(MixedRetired {
                        cause: MixedRetireCause::Released(_),
                        ..
                    }))
            )
        )
    }
}

pub(super) struct RawSource {
    pub(super) input: SimulatedNoteInput,
    pub(super) generation: ConnectionGeneration,
}

pub(super) fn raw_source(index: usize) -> RawSource {
    raw_source_with_cells(index, 12)
}

pub(super) fn raw_source_with_cells(index: usize, cells: u32) -> RawSource {
    let mut input = SimulatedNoteInput::new(
        EndpointId::new(format!("stage-{index}")).unwrap(),
        InputLimits {
            cells: InputCapacity::new(cells).unwrap(),
            bytes: PreparedBytes::measured(65_536),
        },
    )
    .unwrap();
    let generation = input.begin().unwrap();
    input
        .prepare(
            generation,
            SimulatedInputClock::new(
                issue_epoch().unwrap(),
                SampleTime::ZERO,
                InputTick::new(0),
                InputRate::new(FrameCount::new(1), InputTickSpan::new(1)).unwrap(),
                InputTickSpan::new(0),
            ),
        )
        .unwrap();
    input.start(generation).unwrap();
    RawSource { input, generation }
}

/// The raw side of the bridge: either standalone raw owners or the raw inputs
/// of one serial capture session feeding the actual recorder.
pub(super) trait RawBackend {
    fn generation(&self, source: Source) -> ConnectionGeneration;

    fn preflight(
        &self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputCustodyPreflight, InputError>;

    fn offer(
        &mut self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputEventId, InputError>;
    fn frontier(&mut self, source: Source, at: SampleTime) -> InputEventId;
    fn matched_onset(
        &self,
        source: Source,
        id: InputEventId,
    ) -> Result<Option<InputEventId>, InputError>;
}

pub(super) struct SerialRaw {
    pub(super) owner: InputCaptureSession,
    pub(super) generations: [ConnectionGeneration; 2],
}

/// A recording-session error other than raw admission is outside this fixture.
pub(super) fn raw_admission(error: InputCaptureError) -> InputError {
    match error {
        InputCaptureError::Input(error) => error,
        other => panic!("serial capture failed outside raw admission: {other}"),
    }
}

impl RawBackend for SerialRaw {
    fn generation(&self, source: Source) -> ConnectionGeneration {
        self.generations[source.index()]
    }

    fn preflight(
        &self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputCustodyPreflight, InputError> {
        let generation = self.generations[source.index()];
        self.owner
            .input(generation)
            .ok_or(InputError::Stale)?
            .preflight_observation_custody(
                generation,
                InputObservation::Message {
                    tick: InputTick::new(at.as_u64()),
                    arrival: at,
                    input: original,
                },
            )
    }

    fn offer(
        &mut self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<InputEventId, InputError> {
        self.owner
            .offer_message(
                self.generations[source.index()],
                InputTick::new(at.as_u64()),
                at,
                original,
            )
            .map_err(raw_admission)
    }

    fn frontier(&mut self, source: Source, at: SampleTime) -> InputEventId {
        self.owner
            .advance_frontier(
                self.generations[source.index()],
                InputTick::new(at.as_u64()),
            )
            .unwrap()
    }

    fn matched_onset(
        &self,
        source: Source,
        id: InputEventId,
    ) -> Result<Option<InputEventId>, InputError> {
        self.owner
            .input(self.generations[source.index()])
            .ok_or(InputError::Stale)?
            .matched_onset(id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OnsetAtTeardown {
    Live {
        identity: NoteIdentity,
        location: OnsetLocation,
    },
    Refused(IngressRefused),
}

/// Stage packet cells, protected release/lift places and retained onset
/// results are distinct charges. An unstaged pedal latch owns only a raw link,
/// not a stage place. Refused-onset and staged-lift records cross-reference
/// existing charges; they are not additional credits.
#[derive(Debug, PartialEq)]
pub(super) struct BridgeTeardown {
    pub(super) raw_issued: Vec<(Source, InputEventId, Option<InputEventId>)>,
    pub(super) unoffered: Vec<RawHandoff>,
    pub(super) terminal_bends: Vec<TerminalBendSubmission>,
    pub(super) reservations: Vec<(Source, Occurrence, InputEventId)>,
    pub(super) pedal_lifts: Vec<(Source, MidiChannel, Occurrence, InputEventId)>,
    /// Cross-references an unoffered lift's raw ID to its raw down ID.
    pub(super) staged_pedal_lifts: Vec<(InputEventId, InputEventId)>,
    pub(super) unstaged_pedals: Vec<(Source, MidiChannel, Occurrence, InputEventId)>,
    pub(super) onsets: Vec<(Occurrence, OnsetAtTeardown)>,
    pub(super) refused_onsets: Vec<(RefusedOnsetTombstone, RefusedOnsetPending)>,
    pub(super) split_pedals: Vec<(SplitPedalLatch, SplitPedalPending)>,
}
