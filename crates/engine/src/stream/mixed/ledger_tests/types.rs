//! Model inputs, outcomes and refusals.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ModelSource {
    First,
    Second,
}

impl ModelSource {
    pub(super) const fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OccurrenceId(pub(super) u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Key {
    pub(super) source: ModelSource,
    pub(super) channel: MidiChannel,
    pub(super) note: MidiNote,
}

#[derive(Debug)]
pub(super) struct Attempt {
    pub(super) id: OccurrenceId,
    pub(super) key: Key,
    pub(super) input: Midi1Input,
    pub(super) mapped_at: Option<SampleTime>,
}

pub(super) enum RingPacket {
    Onset(Attempt),
    Ordinary,
    Release {
        id: OccurrenceId,
        key: Key,
        input: Midi1Input,
        mapped_at: Option<SampleTime>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MergedHeadKind {
    Onset,
    Release,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NoCreditReason {
    SourceReserve,
    RawCapture,
    Tracker,
    Ingress,
    Results,
    Ledger,
    OccurrenceIdentity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TerminalReason {
    NoCredit(NoCreditReason),
    Order,
    ReleaseIdentity,
    MissingReleaseStamp,
    IngressRelease(IngressRefused),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CauseOrigin {
    SourceLocal,
    SharedState,
}

impl TerminalReason {
    pub(super) const fn origin(self) -> CauseOrigin {
        match self {
            Self::NoCredit(NoCreditReason::SourceReserve | NoCreditReason::RawCapture)
            | Self::Order
            | Self::MissingReleaseStamp => CauseOrigin::SourceLocal,
            Self::NoCredit(_) | Self::ReleaseIdentity | Self::IngressRelease(_) => {
                CauseOrigin::SharedState
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TerminalFault {
    pub(super) original: Midi1Input,
    pub(super) reason: TerminalReason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OnsetPreflight {
    Ready,
    Retry,
    NoCredit(NoCreditReason),
    Order,
    Halted,
}

pub(super) struct SourceHold {
    pub(super) id: OccurrenceId,
    pub(super) key: Key,
    pub(super) mapped_at: Option<SampleTime>,
    pub(super) release_queued: bool,
    pub(super) retired: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct RetryToken {
    pub(super) id: OccurrenceId,
    pub(super) source: ModelSource,
}

#[derive(Debug, PartialEq)]
pub(super) enum RetryError {
    Stale(RetryToken),
    Blocked(RetryToken),
    Halted(RetryToken),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ReleaseAttemptId(pub(super) u64);

#[derive(Debug, PartialEq)]
pub(super) struct ReleaseRetryToken {
    pub(super) id: ReleaseAttemptId,
    pub(super) source: ModelSource,
}

#[derive(Debug, PartialEq)]
pub(super) enum ReleaseRetryError {
    Stale(ReleaseRetryToken),
    Blocked(ReleaseRetryToken),
    Halted(ReleaseRetryToken),
    MissingStamp(ReleaseRetryToken),
}

pub(super) struct PendingRelease {
    pub(super) id: ReleaseAttemptId,
    pub(super) input: Midi1Input,
    pub(super) mapped_at: Option<SampleTime>,
}

pub(super) struct PendingRetry {
    pub(super) attempt: Attempt,
    pub(super) charge: Counts,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Retirement {
    pub(super) id: OccurrenceId,
    pub(super) key: Key,
    pub(super) input: Midi1Input,
    pub(super) returned: Counts,
}

#[derive(Debug)]
pub(super) enum SubmitError {
    NoCredit(Midi1Input, NoCreditReason),
    Retry(RetryToken),
    Order(Midi1Input),
    Halted(Midi1Input),
}

#[derive(Debug, PartialEq)]
pub(super) enum ReleaseOfferError {
    Blocked(ReleaseRetryToken),
    Order(Midi1Input),
    Halted(Midi1Input),
    Unmatched(Midi1Input),
    IdentityExhausted(Midi1Input),
    MissingStamp(Midi1Input),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ReleaseOffer {
    Queued(OccurrenceId),
    Retired(OccurrenceId),
    Unmatched(Midi1Input),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ReleaseRoute {
    pub(super) id: OccurrenceId,
    pub(super) raw: bool,
    pub(super) ingress: bool,
}

pub(super) struct Entry {
    pub(super) id: OccurrenceId,
    pub(super) key: Key,
    pub(super) input: Midi1Input,
    pub(super) mapped_at: Option<SampleTime>,
    pub(super) source_release: Option<(Midi1Input, Option<SampleTime>)>,
    pub(super) released: bool,
    pub(super) raw_held: bool,
    pub(super) raw_onset: Option<InputEventId>,
    pub(super) raw_release: Option<InputEventId>,
    pub(super) ingress_held: bool,
    pub(super) ingress_disposition: IngressDisposition,
    pub(super) ingress_command: Option<(MixedIngressCommandId, MixedIngressRequest)>,
    /// The handle the merger minted when it staged this entry's onset.
    pub(super) ingress_occurrence: Option<LiveOccurrenceId>,
    pub(super) ingress_release_command: Option<(MixedIngressCommandId, MixedIngressRequest)>,
    pub(super) ingress_release_result: Option<Result<MixedRetired, IngressRefused>>,
    pub(super) result_held: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum IngressResultBindError {
    State,
    WrongCommand,
    WrongRequest,
    WrongOutcome,
    DuplicateIdentity,
}

#[derive(Debug, PartialEq)]
pub(super) enum IngressReleaseSubmitError {
    State,
    TerminalRefused(IngressRefused),
    Submit(MixedReleaseSubmitError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum IngressDisposition {
    Pending,
    Accepted(NoteIdentity),
    Refused(IngressRefused),
    FakeRefused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RawReceiptSettlementError {
    Unreleased,
    BoundToRealInput,
    UnboundOnset,
    WrongOnset,
    WrongRelease,
    Undelivered,
    WrongOccurrence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RawOnsetBindError {
    State,
    Duplicate,
    SourceGeneration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Counts {
    pub(super) tracker: usize,
    pub(super) ingress: usize,
    pub(super) results: usize,
    pub(super) ledger: usize,
}
