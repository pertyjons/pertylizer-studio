//! Joined owners and their traces.
use super::*;

/// Owning failure from reunion or a later joined-owner operation.
pub(super) enum RawJoinError {
    Reunion(Box<InputReuniteError>),
    Joined {
        owner: Box<InputCaptureSession>,
        error: InputCaptureError,
    },
}

/// Reunite the settled raw owner, acknowledge both sources quiescent, finalize the take
/// and collect every remaining receipt.
pub(super) fn reunite_raw(
    audio: InputCaptureAudio,
    control: InputCaptureControl,
    generations: [ConnectionGeneration; 2],
) -> (Vec<RawReceipt>, Option<RawJoinError>) {
    let mut owner = match audio.reunite(control) {
        Ok(owner) => owner,
        Err(error) => return (Vec::new(), Some(RawJoinError::Reunion(error))),
    };
    for generation in generations {
        if let Err(error) = owner.acknowledge_input_quiescence(generation) {
            return (
                Vec::new(),
                Some(RawJoinError::Joined {
                    owner: Box::new(owner),
                    error,
                }),
            );
        }
    }
    if let Err(error) = owner.finalize() {
        return (
            Vec::new(),
            Some(RawJoinError::Joined {
                owner: Box::new(owner),
                error,
            }),
        );
    }
    let mut receipts = Vec::new();
    for generation in generations {
        loop {
            match owner.collect_input(generation) {
                Ok(Some(receipt)) => receipts.push(receipt.into()),
                Ok(None) => break,
                Err(error) => {
                    return (
                        receipts,
                        Some(RawJoinError::Joined {
                            owner: Box::new(owner),
                            error,
                        }),
                    );
                }
            }
        }
    }
    (receipts, None)
}

pub(super) struct Joined {
    pub(super) queue_owners: Vec<OwnerQueuePeaks>,
    pub(super) raw_packet_peak: QueuePeak,
    pub(super) raw_completion_peak: QueuePeak,
    pub(super) raw_command_peak: QueuePeak,
    pub(super) raw_action_peak: QueuePeak,
    pub(super) source_peaks: [MixedTransferPlaces; 2],
    pub(super) stage_peaks: [CellPeaks; 2],
    pub(super) raw_input_peaks: [CellPeaks; 2],
    pub(super) mixed_layout: ChannelLayout,
    pub(super) teardown: MixedBridgeTeardown,
    pub(super) admitted: Vec<Admitted>,
    pub(super) settled: Vec<(MixedSourcePacketId, Settled)>,
    /// Every raw receipt: those collected while running, then those joined teardown
    /// collected.
    pub(super) receipts: Vec<RawReceipt>,
    /// Whether raw capture had halted before join stopped it: a host-wide fault, or raw
    /// capture interrupting itself.
    pub(super) raw_halted: bool,
    /// Whether a host-wide terminal fault halted the sources, including during join.
    pub(super) host_halted: bool,
    pub(super) raw_errors: Vec<String>,
    pub(super) raw_command_outcomes: Vec<(LoopTransferId, LoopTransferOutcome)>,
    pub(super) raw_unexpected_command: bool,
    pub(super) raw_play_id: LoopTransferId,
    pub(super) raw_collect_refusals: Vec<Box<(LoopTransferCompletion, LoopTransferError)>>,
    pub(super) raw_cancel_refusals: Vec<(LoopTransferPacket, LoopTransferError)>,
    pub(super) raw_receipt_errors: Vec<(ConnectionGeneration, InputError)>,
    pub(super) raw_join_error: Option<RawJoinError>,
    pub(super) raw_packet_errors: Vec<InputCaptureError>,
    pub(super) raw_render_error: Option<LoopSessionError>,
    pub(super) raw_usage_error: Option<perty_engine::render::RehearsalUsageError>,
    pub(super) errors: Vec<MixedBridgeError>,
    pub(super) unexamined: Vec<(usize, InputObservation)>,
    pub(super) retired: Vec<InputObservation>,
    pub(super) halted_sends: Vec<(usize, InputObservation)>,
    pub(super) rendered: Vec<f32>,
    pub(super) bridge: bool,
    /// Every retired owner's joined teardown, oldest first.
    pub(super) retired_reset: Vec<MixedBridgeRetiredTeardown>,
}

impl Joined {
    pub(super) fn frame_samples(&self, range: std::ops::Range<usize>) -> &[f32] {
        let channels = self.mixed_layout.channels();
        &self.rendered[range.start * channels..range.end * channels]
    }

    /// Rule 1.10: every message handed to the bridge is in exactly one sound place, and
    /// every raw admission has exactly one raw receipt that names its own observation and
    /// its admission-time link. Where raw linked a key-up, sound paired it on its own
    /// with that same onset: raw admitted every earlier packet of the source, so both
    /// pairings saw the same sequence.
    pub(super) fn assert_each_packet_once(&self) {
        assert!(
            self.raw_errors.is_empty(),
            "raw host errors: {:?}",
            self.raw_errors
        );
        assert!(self.raw_packet_errors.is_empty());
        assert!(self.raw_render_error.is_none());
        assert!(self.raw_usage_error.is_none());
        assert!(self.raw_collect_refusals.is_empty());
        assert!(self.raw_cancel_refusals.is_empty());
        assert!(self.raw_receipt_errors.is_empty());
        match &self.raw_join_error {
            None => {}
            Some(RawJoinError::Reunion(error)) => {
                panic!("raw reunion retained its owners: {:?}", error.error());
            }
            Some(RawJoinError::Joined { owner, error }) => {
                panic!(
                    "raw joined owner failed after {:?}: {error:?}",
                    owner.acknowledged()
                );
            }
        }
        assert!(!self.raw_unexpected_command);
        if !self.raw_halted && !self.host_halted && !self.rendered.is_empty() {
            assert!(matches!(
                self.raw_command_outcomes.as_slice(),
                [(id, LoopTransferOutcome::Command(receipt))]
                    if *id == self.raw_play_id
                        && receipt.boundary.command == SessionCommand::Play
                        && matches!(receipt.outcome, SessionOutcome::Applied { .. })
            ));
        }
        if self.bridge {
            for admitted in self
                .admitted
                .iter()
                .filter(|admitted| admitted.is_message())
            {
                let places: Vec<_> = self
                    .settled
                    .iter()
                    .filter(|(packet, _)| *packet == admitted.packet)
                    .collect();
                assert_eq!(
                    places.len(),
                    1,
                    "packet {:?} ({:?}) is in {places:?}",
                    admitted.packet,
                    admitted.observation
                );
            }
        }
        for (packet, _) in &self.settled {
            assert!(
                admitted_in(&self.admitted, *packet).is_message(),
                "settled packet {packet:?} was never handed on as a message"
            );
        }
        for (onset, _) in self.teardown.open() {
            assert!(onset.is_some(), "every merger handle names its onset");
        }
        for old in &self.retired_reset {
            assert!(
                old.unclassified().is_empty(),
                "old reset handles are classified"
            );
            assert!(
                old.unmatched().is_empty(),
                "reset receipt matches old handles"
            );
        }
        self.assert_sound_pairs_as_raw_links();
        for admitted in &self.admitted {
            let RawAdmission::Admitted { id, link } = admitted.raw else {
                continue;
            };
            let receipts: Vec<_> = self
                .receipts
                .iter()
                .filter(|receipt| receipt.id == id)
                .collect();
            assert_eq!(receipts.len(), 1, "raw {id:?} has {receipts:?}");
            assert_eq!(receipts[0].observation, admitted.observation);
            assert_eq!(
                receipts[0].matched_onset, link,
                "the receipt's link is the admission-time link"
            );
        }
        // Starting an input admits its start fence, which no ring carried.
        let start_fence = |receipt: &RawReceipt| {
            receipt.id.serial() == 1
                && receipt.observation
                    == InputObservation::Frontier {
                        tick: InputTick::new(0),
                    }
        };
        let mut starts = Vec::new();
        for receipt in &self.receipts {
            if self
                .admitted
                .iter()
                .any(|admitted| admitted.raw_id() == Some(receipt.id))
            {
                continue;
            }
            assert!(
                start_fence(receipt),
                "receipt {receipt:?} names no admission"
            );
            starts.push(receipt.id.generation());
        }
        let mut generations: Vec<_> = self
            .admitted
            .iter()
            .filter_map(|admitted| admitted.raw_id().map(InputEventId::generation))
            .collect();
        generations.sort_unstable_by_key(|generation| format!("{generation:?}"));
        generations.dedup();
        starts.sort_unstable_by_key(|generation| format!("{generation:?}"));
        assert!(
            generations
                .iter()
                .all(|generation| starts.contains(generation)),
            "every admitting input returned its start fence: {starts:?}"
        );
        assert_eq!(starts.len(), 2, "one start fence per input");
    }

    /// Each settled key-up's sound pairing, `None` when unpaired, equals raw's
    /// admission-time link for every key-up raw admitted.
    pub(super) fn assert_sound_pairs_as_raw_links(&self) {
        for (packet, settled) in &self.settled {
            let paired = match settled {
                Settled::Report(report) => match report.outcome() {
                    MixedBridgeOutcome::KeyUp { onset, .. } => Some(onset),
                    _ => continue,
                },
                Settled::Stage(Ok(MixedStaged::Split(split))) | Settled::Pump(split) => match split
                {
                    MixedSplit::AfterRefusedOnset { onset, .. } => Some(*onset),
                    MixedSplit::Unpaired => None,
                    _ => continue,
                },
                _ => continue,
            };
            let RawAdmission::Admitted { link, .. } = admitted_in(&self.admitted, *packet).raw
            else {
                continue;
            };
            let raw_onset = paired.map(|onset| {
                admitted_in(&self.admitted, onset)
                    .raw_id()
                    .expect("raw admitted every packet before a raw-admitted key-up")
            });
            assert_eq!(link, raw_onset, "key-up {packet:?} pairs as raw links it");
        }
    }

    /// What raw capture did with `packet`: its receipt's state, or `NotOffered`.
    pub(super) fn raw_state(&self, packet: MixedSourcePacketId) -> RawState {
        let Some(raw) = admitted_in(&self.admitted, packet).raw_id() else {
            return RawState::NotOffered;
        };
        self.receipts
            .iter()
            .find(|receipt| receipt.id == raw)
            .map(|receipt| receipt.state)
            .unwrap_or_else(|| panic!("raw {raw:?} has no receipt"))
    }

    pub(super) fn sound(&self, packet: MixedSourcePacketId) -> Settled {
        self.settled
            .iter()
            .find(|(id, _)| *id == packet)
            .map(|(_, settled)| *settled)
            .unwrap_or_else(|| panic!("packet {packet:?} has no sound place"))
    }

    pub(super) fn packet_of(&self, source: usize, frames: u64) -> MixedSourcePacketId {
        packet_in(&self.admitted, source, frames)
    }

    pub(super) fn report_of(&self, packet: MixedSourcePacketId) -> Option<MixedBridgeReport> {
        report_in(&self.settled, packet)
    }

    /// Every message's two final states, raw and sound, in ring order.
    pub(super) fn ledger(&self) -> Vec<(MixedSourcePacketId, RawState, Settled)> {
        self.admitted
            .iter()
            .filter(|admitted| admitted.is_message())
            .map(|admitted| {
                (
                    admitted.packet,
                    self.raw_state(admitted.packet),
                    self.sound(admitted.packet),
                )
            })
            .collect()
    }
}

/// Everything raw capture produced in one run, with raw IDs renamed `r<source>#<serial>`
/// so two runs compare.
pub(super) fn raw_trace(admitted: &[Admitted], receipts: &[RawReceipt]) -> Vec<String> {
    // A start fence was never admitted through a ring; its input's other admissions
    // name its source.
    let name = |raw: InputEventId| {
        let admitted = admitted
            .iter()
            .find(|admitted| admitted.packet.connection() == raw.generation())
            .expect("an input with admissions");
        format!("r{}#{}", admitted.source, raw.serial())
    };
    let mut trace: Vec<_> = receipts
        .iter()
        .map(|receipt| {
            format!(
                "{} {:?} link {:?} {:?}",
                name(receipt.id),
                receipt.observation,
                receipt.matched_onset.map(name),
                receipt.state
            )
        })
        .collect();
    trace.sort();
    trace
}

pub(super) fn silent(samples: &[f32]) -> bool {
    samples.iter().all(|sample| *sample == 0.0)
}

pub(super) fn identity_of(report: MixedBridgeReport) -> NoteIdentity {
    match report.outcome() {
        MixedBridgeOutcome::NoteOn(Ok(identity)) => identity,
        other => panic!("not an accepted onset: {other:?}"),
    }
}
