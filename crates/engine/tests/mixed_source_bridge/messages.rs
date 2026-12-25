//! Notes, pedals and admitted packets.
use super::*;

pub(super) fn note_on(raw: u8) -> Midi1Input {
    Midi1Input::from_bytes([0x90, raw, 100]).expect("note-on")
}

pub(super) fn note_off(raw: u8) -> Midi1Input {
    Midi1Input::from_bytes([0x80, raw, 0]).expect("note-off")
}

pub(super) fn bend(value: u16) -> Midi1Input {
    let bytes = [0xe0, (value & 0x7f) as u8, (value >> 7) as u8];
    Midi1Input::from_bytes(bytes).expect("pitch bend")
}

pub(super) fn sustain(down: bool) -> Midi1Input {
    channel_sustain(0, down)
}

/// A note-on on the zero-based MIDI channel `channel`.
pub(super) fn channel_note_on(channel: u8, raw: u8) -> Midi1Input {
    Midi1Input::from_bytes([0x90 + channel, raw, 100]).expect("note-on")
}

pub(super) fn channel_note_off(channel: u8, raw: u8) -> Midi1Input {
    Midi1Input::from_bytes([0x80 + channel, raw, 0]).expect("note-off")
}

pub(super) fn channel_sustain(channel: u8, down: bool) -> Midi1Input {
    Midi1Input::from_bytes([0xb0 + channel, 64, if down { 127 } else { 0 }]).expect("sustain")
}

pub(super) fn message(frames: u64, input: Midi1Input) -> InputObservation {
    InputObservation::Message {
        tick: InputTick::new(frames),
        arrival: at(frames),
        input,
    }
}

pub(super) fn frontier(frames: u64) -> InputObservation {
    InputObservation::Frontier {
        tick: InputTick::new(frames),
    }
}

/// How one source message handed to the bridge was settled, or where it was at teardown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Settled {
    /// The stage call's own return.
    Stage(Result<MixedStaged, MixedBridgeError>),
    /// A pump split.
    Pump(MixedSplit),
    /// A collected report.
    Report(MixedBridgeReport),
    /// Still held by the bridge at joined teardown.
    Held(MixedSourceCustody),
}

/// What raw capture did with one source packet the host handed on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum RawAdmission {
    /// Raw capture admitted it with this ID and admission-time `matched_onset` link.
    Admitted {
        id: InputEventId,
        link: Option<InputEventId>,
    },
    /// Raw capture had already interrupted itself, so the host offered it nothing.
    Interrupted,
}

/// One source packet the host handed on, message or frontier, with its two identities
/// kept apart: the source ring's, which sound uses, and raw capture's outcome.
#[derive(Clone, Copy, Debug)]
pub(super) struct Admitted {
    pub(super) source: usize,
    pub(super) packet: MixedSourcePacketId,
    pub(super) observation: InputObservation,
    pub(super) raw: RawAdmission,
}

impl Admitted {
    pub(super) const fn is_message(&self) -> bool {
        matches!(self.observation, InputObservation::Message { .. })
    }

    pub(super) const fn raw_id(&self) -> Option<InputEventId> {
        match self.raw {
            RawAdmission::Admitted { id, .. } => Some(id),
            RawAdmission::Interrupted => None,
        }
    }

    pub(super) fn at(&self, source: usize, frames: u64) -> bool {
        self.source == source
            && matches!(self.observation, InputObservation::Message { tick, .. } if tick == InputTick::new(frames))
    }
}

/// The source ID of `source`'s message stamped `frames`.
pub(super) fn packet_in(admitted: &[Admitted], source: usize, frames: u64) -> MixedSourcePacketId {
    admitted
        .iter()
        .find(|admitted| admitted.at(source, frames))
        .map(|admitted| admitted.packet)
        .unwrap_or_else(|| panic!("source {source} handed on a message at {frames}"))
}

pub(super) fn admitted_in(admitted: &[Admitted], packet: MixedSourcePacketId) -> Admitted {
    admitted
        .iter()
        .find(|admitted| admitted.packet == packet)
        .copied()
        .unwrap_or_else(|| panic!("packet {packet:?} was never handed on"))
}

pub(super) fn report_in(
    settled: &[(MixedSourcePacketId, Settled)],
    packet: MixedSourcePacketId,
) -> Option<MixedBridgeReport> {
    settled.iter().find_map(|(id, settled)| match settled {
        Settled::Report(report) if *id == packet => Some(*report),
        _ => None,
    })
}

/// What the raw owner finally did with one source packet, from its `InputReceipt`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RawState {
    /// The recorder published the message with this capture disposition.
    Published(CaptureDisposition),
    /// The recorder applied the frontier.
    Fenced,
    /// The recorder refused it.
    Refused,
    /// It was never delivered: teardown or a halt cancelled it.
    Cancelled,
    /// Raw capture had interrupted itself before the packet reached it.
    NotOffered,
}

/// One collected raw receipt, reduced to the fields correlation needs.
#[derive(Debug)]
pub(super) struct RawReceipt {
    pub(super) id: InputEventId,
    pub(super) matched_onset: Option<InputEventId>,
    pub(super) observation: InputObservation,
    pub(super) state: RawState,
    /// Keep the recorder's exact outcome, including its refusal reason. The compact
    /// state above is only for the cross-consumer custody ledger.
    pub(super) outcome: InputOutcome,
}

#[test]
fn terminal_raw_outcome_dominates_late_in_either_completion_order() {
    assert_eq!(
        raw_halt_class(&InputOutcome::Delivered(SessionSourceOutcome::Refused(
            NoteCaptureError::PastBoundary,
        ))),
        Some(RawHaltClass::Late)
    );
    assert_eq!(
        raw_halt_class(&InputOutcome::Delivered(SessionSourceOutcome::Refused(
            NoteCaptureError::TrackerFull,
        ))),
        Some(RawHaltClass::Terminal)
    );
    assert_eq!(
        RawHaltClass::Late.combine(RawHaltClass::Terminal),
        RawHaltClass::Terminal
    );
    assert_eq!(
        RawHaltClass::Terminal.combine(RawHaltClass::Late),
        RawHaltClass::Terminal
    );
}

pub(super) fn raw_halt_class(outcome: &InputOutcome) -> Option<RawHaltClass> {
    perty_engine::host::mixed_input::classify_raw_outcome(outcome)
}

impl From<InputReceipt> for RawReceipt {
    fn from(receipt: InputReceipt) -> Self {
        let state = match &receipt.outcome {
            InputOutcome::Delivered(SessionSourceOutcome::Published(published)) => {
                RawState::Published(published.capture)
            }
            InputOutcome::Delivered(SessionSourceOutcome::Fenced) => RawState::Fenced,
            InputOutcome::Delivered(SessionSourceOutcome::Refused(_))
            | InputOutcome::Refused(_) => RawState::Refused,
            InputOutcome::Delivered(SessionSourceOutcome::Cancelled) | InputOutcome::Cancelled => {
                RawState::Cancelled
            }
        };
        Self {
            id: receipt.id,
            matched_onset: receipt.matched_onset,
            observation: receipt.observation,
            state,
            outcome: receipt.outcome,
        }
    }
}
