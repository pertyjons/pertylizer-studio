//! The raw stage bridge.
use super::*;

/// Actual raw owners serve each source independently. Notes, pedals and bends
/// enter the bounded mixed stage; note releases use the raw owner's same-key link.
pub(super) struct RawStageBridge<R = [RawSource; 2]> {
    pub(super) stage: Stage,
    pub(super) sources: R,
    source_set: MixedSourceSet,
    staged_onsets: Vec<(Source, InputEventId, Occurrence)>,
    /// Source pedal-downs whose stage lift place has not yet been redeemed.
    pub(super) pedal_downs: Vec<(Source, MidiChannel, Occurrence, InputEventId)>,
    /// A staged lift retains its raw down link until selected service or teardown.
    paired_pedal_lifts: Vec<(Occurrence, InputEventId)>,
    /// A raw-admitted down refused at stage still owns its source latch.
    pub(super) unstaged_pedal_downs: Vec<(Source, MidiChannel, Occurrence, InputEventId)>,
    pub(super) handoffs: Vec<(Occurrence, bool, RawHandoff)>,
    pub(super) onset_results: Vec<(Occurrence, Result<NoteIdentity, IngressRefused>)>,
    /// The merger-minted handle of every staged onset whose release is not yet offered.
    handles: Vec<(Occurrence, LiveOccurrenceId)>,
    /// A refused onset has no mixed handle. Its raw handoff belongs to the
    /// returned split result, while this cell links its future key-up.
    pub(super) refused_onsets: Vec<RefusedOnsetTombstone>,
    /// A command-full down keeps its stage lift place but never enters mixed.
    pub(super) split_pedals: Vec<SplitPedalLatch>,
    /// Every raw ID a raw owner issued to this bridge, with its admission link.
    pub(super) raw_issued: Vec<(Source, InputEventId, Option<InputEventId>)>,
    /// A source-owned bend pending outside the ring blocks that source's frontier.
    pub(super) pending_source_bends: [Option<InputEventId>; 2],
    /// A minted bend whose physical command push failed owns its raw handoff
    /// here, while control owns the terminal command packet.
    pub(super) terminal_bends: Vec<TerminalBendSubmission>,
    next_occurrence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TerminalBendSubmission {
    pub(super) occurrence: Occurrence,
    pub(super) handoff: RawHandoff,
    pub(super) command: super::super::MixedIngressCommandId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SubmittedBend {
    pub(super) occurrence: Occurrence,
    pub(super) handoff: RawHandoff,
    pub(super) command: super::super::MixedIngressCommandId,
    pub(super) request: MixedIngressRequest,
}

impl RawStageBridge {
    pub(super) fn new(cells_per_source: usize) -> Self {
        Self::with_raw(cells_per_source, [raw_source(0), raw_source(1)])
    }
}

impl<R: RawBackend> RawStageBridge<R> {
    pub(super) fn with_raw(cells_per_source: usize, sources: R) -> Self {
        let source_set = MixedSourceSet::prepare(
            sources.generation(Source::First),
            sources.generation(Source::Second),
        )
        .expect("the bridge requires two distinct raw connections");
        Self {
            stage: Stage::new(cells_per_source),
            sources,
            source_set,
            staged_onsets: Vec::new(),
            pedal_downs: Vec::new(),
            paired_pedal_lifts: Vec::new(),
            unstaged_pedal_downs: Vec::new(),
            handoffs: Vec::new(),
            onset_results: Vec::new(),
            handles: Vec::new(),
            refused_onsets: Vec::new(),
            split_pedals: Vec::with_capacity(2 * (cells_per_source - 1)),
            raw_issued: Vec::new(),
            pending_source_bends: [None; 2],
            terminal_bends: Vec::new(),
            next_occurrence: 1,
        }
    }

    fn scope_for_selected(&self, source: Source, packet: Packet) -> MixedLiveScope {
        let raw = self
            .handoffs
            .iter()
            .find(|&&(occurrence, release, handoff)| {
                occurrence == packet.occurrence
                    && release == packet.release
                    && handoff.source == source
            })
            .map(|&(_, _, handoff)| handoff.raw)
            .expect("the selected packet keeps its raw handoff");
        bound_scope(self.source_set, source, raw, packet.original)
    }

    /// A bent-scope onset remains staged, with the same raw handoff, if the
    /// command caller lacks an inherited-bend credit. This focused path keeps
    /// the ordinary note bridge's result and release bookkeeping intact.
    pub(super) fn try_service_onset_in_scope(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
        scope: MixedLiveScope,
    ) -> Result<Option<CombinedResult>, MixedOnsetSubmitError> {
        let Some((source, packet)) = self.stage.peek_next() else {
            return Ok(None);
        };
        assert_eq!(scope, self.scope_for_selected(source, packet));
        let Midi1Event::NoteOn { key, velocity } = packet.original.event() else {
            panic!("the focused bridge services only an onset");
        };
        let origin = MixedIngressOriginId(packet.occurrence.0);
        let (command, request) = control.submit_onset(origin, scope, packet.at, key, velocity)?;
        self.stage.commit_next(source, packet);
        let position = self
            .handoffs
            .iter()
            .position(|&(occurrence, release, _)| occurrence == packet.occurrence && !release)
            .unwrap();
        let (_, _, handoff) = self.handoffs.remove(position);
        assert_eq!(
            (handoff.source, handoff.original, handoff.at),
            (source, packet.original, packet.at)
        );
        let MixedIngressRequest::Onset {
            occurrence: handle, ..
        } = request
        else {
            unreachable!("an onset submit returns its onset request");
        };
        self.handles.push((packet.occurrence, handle));
        audio.service_test_ingress_queue();
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        if let MixedIngressOutcome::Onset(onset) = result.outcome {
            self.onset_results.push((packet.occurrence, onset));
        }
        Ok(Some(CombinedResult {
            handoff,
            occurrence: packet.occurrence,
            handle,
            disposition: MixedDisposition::Result(result.outcome),
        }))
    }

    /// At the stage's selected head, a settled command-ring shortage may be
    /// reported as a per-occurrence split refusal. This is a private policy
    /// choice at this service point, not a claim that a later lift cannot free
    /// room. The existing stage selector chooses the service head.
    pub(super) fn service_onset_or_refuse_full(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
        scope: MixedLiveScope,
    ) -> Result<Option<OnsetDecision>, MixedOnsetSubmitError> {
        match self.try_service_onset_in_scope(control, audio, scope) {
            Ok(Some(result)) => Ok(Some(OnsetDecision::Admitted(result))),
            Ok(None) => Ok(None),
            Err(MixedOnsetSubmitError::Full)
                if control.ingress_outstanding == super::super::MixedIngressQueueCount::NONE
                    && control.ingress_room() < 2 =>
            {
                let (source, packet) = self
                    .stage
                    .peek_next()
                    .expect("a refused onset remains the selected stage head");
                let position = self
                    .handoffs
                    .iter()
                    .position(|&(occurrence, release, _)| {
                        occurrence == packet.occurrence && !release
                    })
                    .expect("the selected onset keeps its raw handoff");
                self.stage.commit_next(source, packet);
                let (_, _, handoff) = self.handoffs.remove(position);
                self.refused_onsets.push(RefusedOnsetTombstone {
                    source,
                    occurrence: packet.occurrence,
                    onset_raw: handoff.raw,
                    reason: MixedOnsetSubmitError::Full,
                });
                Ok(Some(OnsetDecision::Refused(SplitRefusal {
                    handoff,
                    occurrence: packet.occurrence,
                    disposition: SplitDisposition::Onset {
                        reason: MixedOnsetSubmitError::Full,
                    },
                })))
            }
            Err(error) => Err(error),
        }
    }

    /// Redeem one raw-linked key-up against its refused onset, in stage order.
    /// A key-up for an admitted onset stays on the ordinary mixed path.
    pub(super) fn service_refused_key_up(&mut self) -> Option<SplitRefusal> {
        let (source, packet) = self.stage.peek_next()?;
        if !packet.release {
            return None;
        }
        let tombstone = self
            .refused_onsets
            .iter()
            .position(|cell| cell.source == source && cell.occurrence == packet.occurrence)?;
        let handoff = self
            .handoffs
            .iter()
            .position(|&(occurrence, release, handoff)| {
                occurrence == packet.occurrence
                    && release
                    && handoff.link == Some(self.refused_onsets[tombstone].onset_raw)
            })
            .expect("a refused onset's staged key-up keeps its raw handoff");
        self.stage.commit_next(source, packet);
        let (_, _, handoff) = self.handoffs.remove(handoff);
        let ended = self.refused_onsets.swap_remove(tombstone);
        Some(SplitRefusal {
            handoff,
            occurrence: packet.occurrence,
            disposition: SplitDisposition::KeyUpAfterOnset {
                onset_raw: ended.onset_raw,
                reason: ended.reason,
            },
        })
    }

    pub(super) fn offer(
        &mut self,
        source: Source,
        at: u64,
        original: Midi1Input,
    ) -> Result<Occurrence, BridgeRefused> {
        let handoff = self.admit_raw(source, SampleTime::new(at), original)?;
        self.stage_handoff(handoff)
    }

    /// Raw admission is unique even when a later stage refusal retains this
    /// handoff. The matched release link is captured before raw reaping.
    pub(super) fn admit_raw(
        &mut self,
        source: Source,
        at: SampleTime,
        original: Midi1Input,
    ) -> Result<RawHandoff, BridgeRefused> {
        let raw = self
            .sources
            .offer(source, at, original)
            .map_err(|error| BridgeRefused::Raw {
                source,
                original,
                at,
                error,
            })?;
        assert_eq!(
            self.source_set.resolve(raw.generation()),
            Ok(source.bound()),
            "raw admission changed the bound source identity"
        );
        let mut handoff = RawHandoff {
            source,
            raw,
            link: None,
            original,
            at,
        };
        let link = self.sources.matched_onset(source, raw);
        self.raw_issued
            .push((source, raw, link.as_ref().ok().copied().flatten()));
        handoff.link = link.map_err(|error| BridgeRefused::Lane {
            handoff,
            reason: LaneRefusal::Link(error),
        })?;
        Ok(handoff)
    }

    /// Stage one already raw-admitted packet. Only a clean bend capacity
    /// refusal may be retried with this exact handoff in the source bridge.
    pub(super) fn stage_handoff(
        &mut self,
        handoff: RawHandoff,
    ) -> Result<Occurrence, BridgeRefused> {
        let RawHandoff {
            source,
            raw,
            original,
            at,
            ..
        } = handoff;
        let refuse = |reason| BridgeRefused::Lane { handoff, reason };
        match original.event() {
            Midi1Event::NoteOn { .. } => {
                let occurrence = Occurrence(self.next_occurrence);
                self.stage
                    .onset(
                        source,
                        Packet {
                            occurrence,
                            original,
                            at,
                            release: false,
                        },
                    )
                    .map_err(|refusal| refuse(LaneRefusal::Stage(refusal)))?;
                self.next_occurrence += 1;
                self.staged_onsets.push((source, raw, occurrence));
                self.handoffs.push((occurrence, false, handoff));
                Ok(occurrence)
            }
            Midi1Event::KeyRelease { .. } => {
                let onset = handoff.link.ok_or(refuse(LaneRefusal::UnmatchedRelease))?;
                let position = self
                    .staged_onsets
                    .iter()
                    .position(|&(owner, id, _)| owner == source && id == onset)
                    .ok_or(refuse(LaneRefusal::UnstagedOnset))?;
                let (_, _, occurrence) = self.staged_onsets[position];
                self.stage
                    .release(
                        source,
                        Packet {
                            occurrence,
                            original,
                            at,
                            release: true,
                        },
                    )
                    .map_err(|refusal| refuse(LaneRefusal::Stage(refusal)))?;
                let (_, redeemed, _) = self.staged_onsets.swap_remove(position);
                assert_eq!(redeemed, onset);
                self.handoffs.push((occurrence, true, handoff));
                Ok(occurrence)
            }
            Midi1Event::Sustain { down } => {
                assert_eq!(handoff.link, None);
                let occurrence = Occurrence(self.next_occurrence);
                self.next_occurrence += 1;
                let charge = match self.stage.pedal(
                    source,
                    Packet {
                        occurrence,
                        original,
                        at,
                        release: false,
                    },
                ) {
                    Ok(charge) => charge,
                    Err(StageRefusal::UnstagedPedal(down_occurrence)) => {
                        let position = self
                            .unstaged_pedal_downs
                            .iter()
                            .position(|&(owner, channel, id, _)| {
                                (owner, channel, id)
                                    == (source, original.channel(), down_occurrence)
                            })
                            .expect("an unstaged pedal edge names its raw down");
                        let down_raw = self.unstaged_pedal_downs[position].3;
                        if !down {
                            let (_, _, _, redeemed) =
                                self.unstaged_pedal_downs.swap_remove(position);
                            assert_eq!(redeemed, down_raw);
                        }
                        return Err(refuse(LaneRefusal::UnstagedPedal { down_raw }));
                    }
                    Err(refusal) => {
                        if down
                            && self.stage.lanes[source.index()]
                                .unstaged_pedal_downs
                                .iter()
                                .any(|&(_, id)| id == occurrence)
                        {
                            self.unstaged_pedal_downs.push((
                                source,
                                original.channel(),
                                occurrence,
                                raw,
                            ));
                        }
                        return Err(refuse(LaneRefusal::Stage(refusal)));
                    }
                };
                match charge {
                    StagePedalCharge::ReservedLift => {
                        self.pedal_downs
                            .push((source, original.channel(), occurrence, raw))
                    }
                    StagePedalCharge::RedeemedLift(down) => {
                        let position = self
                            .pedal_downs
                            .iter()
                            .position(|&(owner, channel, id, _)| {
                                (owner, channel, id) == (source, original.channel(), down)
                            })
                            .expect("a protected lift names its raw pedal-down");
                        let (_, _, _, down_raw) = self.pedal_downs.swap_remove(position);
                        assert!(self.raw_issued.contains(&(source, down_raw, None)));
                        self.paired_pedal_lifts.push((occurrence, down_raw));
                    }
                    StagePedalCharge::Ordinary => {}
                }
                self.handoffs.push((occurrence, false, handoff));
                Ok(occurrence)
            }
            Midi1Event::PitchBend { .. } => {
                assert_eq!(handoff.link, None);
                let occurrence = Occurrence(self.next_occurrence);
                self.stage
                    .bend(
                        source,
                        Packet {
                            occurrence,
                            original,
                            at,
                            release: false,
                        },
                    )
                    .map_err(|refusal| refuse(LaneRefusal::Stage(refusal)))?;
                self.next_occurrence += 1;
                self.handoffs.push((occurrence, false, handoff));
                Ok(occurrence)
            }
        }
    }

    pub(super) fn frontier(&mut self, source: Source, at: u64) {
        assert!(
            self.pending_source_bends[source.index()].is_none(),
            "a frontier cannot overtake a source-owned pending bend"
        );
        let frontier = self.sources.frontier(source, SampleTime::new(at));
        assert_eq!(
            self.source_set.resolve(frontier.generation()),
            Ok(source.bound())
        );
        assert_eq!(self.sources.matched_onset(source, frontier), Ok(None));
        self.raw_issued.push((source, frontier, None));
        self.stage.frontier(source, SampleTime::new(at)).unwrap();
    }

    /// Commit one selected pedal after its mixed submission or named split.
    fn take_selected_pedal(
        &mut self,
        source: Source,
        packet: Packet,
    ) -> (RawHandoff, Option<InputEventId>) {
        self.stage.commit_next(source, packet);
        let position = self
            .handoffs
            .iter()
            .position(|&(occurrence, release, _)| occurrence == packet.occurrence && !release)
            .expect("a selected pedal keeps its raw handoff");
        let (_, _, handoff) = self.handoffs.remove(position);
        assert_eq!(
            (handoff.source, handoff.original, handoff.at),
            (source, packet.original, packet.at)
        );
        let paired_down_raw = self
            .paired_pedal_lifts
            .iter()
            .position(|&(occurrence, _)| occurrence == packet.occurrence)
            .map(|position| self.paired_pedal_lifts.swap_remove(position).1);
        (handoff, paired_down_raw)
    }

    /// A pedal is submitted only from the selected stage head. A caller-side
    /// refusal leaves that head and its raw handoff available for retry.
    pub(super) fn service_pedal(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
    ) -> Result<Option<PedalCombinedResult>, MixedPedalSubmitError> {
        let Some((source, packet)) = self.stage.peek_next() else {
            return Ok(None);
        };
        let Midi1Event::Sustain { down } = packet.original.event() else {
            panic!("the focused pedal service requires a selected pedal head");
        };
        assert!(
            !self.split_pedals.iter().any(|latch| {
                latch.source == source && latch.channel == packet.original.channel()
            }),
            "a split pedal scope must use the split-aware service"
        );
        let submitted = control.submit_pedal(
            MixedIngressOriginId(packet.occurrence.0),
            self.scope_for_selected(source, packet),
            packet.at,
            down,
        )?;
        let (handoff, paired_down_raw) = self.take_selected_pedal(source, packet);
        let outcome = match submitted {
            MixedPedalSubmitted::Redundant => None,
            MixedPedalSubmitted::Command(command, request) => {
                audio.service_test_ingress_queue();
                let result = control.collect_ingress_result().unwrap();
                assert_eq!((result.id, result.request), (command, request));
                Some(result.outcome)
            }
        };
        Ok(Some(PedalCombinedResult {
            handoff,
            occurrence: packet.occurrence,
            paired_down_raw,
            outcome,
        }))
    }

    /// At a quiescent command-ring Full, split an effective down with a
    /// protected stage lift. Later same-scope edges use its raw-linked latch
    /// at their selected stage head, before mixed sees any of them.
    pub(super) fn service_pedal_or_refuse_full(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
    ) -> Result<Option<PedalDecision>, MixedPedalSubmitError> {
        let Some((source, packet)) = self.stage.peek_next() else {
            return Ok(None);
        };
        let Midi1Event::Sustain { down } = packet.original.event() else {
            panic!("the split-aware pedal service requires a selected pedal head");
        };
        let channel = packet.original.channel();
        if let Some(index) = self
            .split_pedals
            .iter()
            .position(|latch| latch.source == source && latch.channel == channel)
        {
            let latch = self.split_pedals[index];
            let (handoff, paired_down_raw) = self.take_selected_pedal(source, packet);
            let disposition = if down {
                assert_eq!(paired_down_raw, None);
                SplitDisposition::RepeatedPedalDown {
                    down_raw: latch.down_raw,
                }
            } else {
                assert_eq!(paired_down_raw, Some(latch.down_raw));
                self.split_pedals.swap_remove(index);
                SplitDisposition::PedalLiftAfterDown {
                    down_raw: latch.down_raw,
                }
            };
            return Ok(Some(PedalDecision::Refused(SplitRefusal {
                handoff,
                occurrence: packet.occurrence,
                disposition,
            })));
        }
        match self.service_pedal(control, audio) {
            Ok(Some(result)) => Ok(Some(PedalDecision::Admitted(result))),
            Ok(None) => Ok(None),
            Err(MixedPedalSubmitError::Full)
                if down
                    && control.ingress_outstanding
                        == super::super::MixedIngressQueueCount::NONE
                    && control.ingress_room() < 2 =>
            {
                let position = self
                    .handoffs
                    .iter()
                    .position(|&(occurrence, release, _)| {
                        occurrence == packet.occurrence && !release
                    })
                    .expect("the selected down keeps its raw handoff");
                let raw = self.handoffs[position].2.raw;
                let reserved = self.pedal_downs.iter().any(|&(owner, held, id, down_raw)| {
                    (owner, held, id, down_raw) == (source, channel, packet.occurrence, raw)
                });
                let staged = self
                    .paired_pedal_lifts
                    .iter()
                    .any(|&(_, down_raw)| down_raw == raw);
                if reserved == staged {
                    return Err(MixedPedalSubmitError::Full);
                }
                let (handoff, paired_down_raw) = self.take_selected_pedal(source, packet);
                assert_eq!((handoff.raw, paired_down_raw), (raw, None));
                assert!(self.split_pedals.len() < 2 * (self.stage.cells_per_source - 1));
                assert!(self.split_pedals.len() < self.split_pedals.capacity());
                self.split_pedals.push(SplitPedalLatch {
                    source,
                    channel,
                    occurrence: packet.occurrence,
                    down_raw: raw,
                });
                Ok(Some(PedalDecision::Refused(SplitRefusal {
                    handoff,
                    occurrence: packet.occurrence,
                    disposition: SplitDisposition::PedalDown {
                        reason: MixedPedalSubmitError::Full,
                    },
                })))
            }
            Err(error) => Err(error),
        }
    }

    /// Move the selected stage bend's raw handoff into its command or result
    /// owner after a command identity has been minted.
    fn take_selected_bend(&mut self, source: Source, packet: Packet) -> RawHandoff {
        self.stage.commit_next(source, packet);
        let position = self
            .handoffs
            .iter()
            .position(|&(occurrence, release, _)| occurrence == packet.occurrence && !release)
            .expect("a selected bend keeps its raw handoff");
        let (_, _, handoff) = self.handoffs.remove(position);
        assert_eq!(
            (handoff.source, handoff.original, handoff.at),
            (source, packet.original, packet.at)
        );
        handoff
    }

    /// A pre-mint refusal retains the selected stage head and raw handoff.
    /// A failed physical push has minted an ID, so its raw handoff instead
    /// follows the pending command into terminal bridge custody.
    pub(super) fn submit_selected_bend(
        &mut self,
        control: &mut MixedOneShotControl,
    ) -> Result<Option<SubmittedBend>, MixedBendSubmitError> {
        let Some((source, packet)) = self.stage.peek_next() else {
            return Ok(None);
        };
        let Midi1Event::PitchBend { value } = packet.original.event() else {
            return Ok(None);
        };
        let cents = crate::quantities::Cents::new(value.as_f32() * 200.0)
            .expect("a validated MIDI bend has finite cents");
        let origin = MixedIngressOriginId(packet.occurrence.0);
        let scope = self.scope_for_selected(source, packet);
        let submitted = control.submit_bend(origin, scope, packet.at, cents);
        let (command, request) = match submitted {
            Ok(submitted) => submitted,
            Err(MixedBendSubmitError::PhysicalPush) => {
                let pending = control
                    .ingress_command_pending
                    .as_ref()
                    .expect("a failed physical push retains its minted bend");
                assert_eq!(
                    pending.request,
                    MixedIngressRequest::Bend {
                        origin,
                        scope,
                        at: packet.at,
                        cents,
                    }
                );
                let command = pending.id;
                let handoff = self.take_selected_bend(source, packet);
                self.terminal_bends.push(TerminalBendSubmission {
                    occurrence: packet.occurrence,
                    handoff,
                    command,
                });
                return Err(MixedBendSubmitError::PhysicalPush);
            }
            Err(error) => return Err(error),
        };
        let handoff = self.take_selected_bend(source, packet);
        Ok(Some(SubmittedBend {
            occurrence: packet.occurrence,
            handoff,
            command,
            request,
        }))
    }

    pub(super) fn service_bend(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
    ) -> Result<Option<BendCombinedResult>, MixedBendSubmitError> {
        let Some(submitted) = self.submit_selected_bend(control)? else {
            return Ok(None);
        };
        audio.service_test_ingress_queue();
        let result = control.collect_ingress_result().unwrap();
        assert_eq!(
            (result.id, result.request),
            (submitted.command, submitted.request)
        );
        Ok(Some(BendCombinedResult {
            handoff: submitted.handoff,
            occurrence: submitted.occurrence,
            outcome: result.outcome,
        }))
    }

    /// Offer a selected note packet to mixed ingress. Selected pedal and bend
    /// heads remain staged for their focused services. A note release names
    /// the handle its onset was staged under and never resolves through a key.
    pub(super) fn service(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
    ) -> Option<CombinedResult> {
        let (source, packet) = self.stage.peek_next()?;
        if !matches!(
            packet.original.event(),
            Midi1Event::NoteOn { .. } | Midi1Event::KeyRelease { .. }
        ) {
            return None;
        }
        self.stage.commit_next(source, packet);
        let position = self
            .handoffs
            .iter()
            .position(|&(occurrence, release, _)| {
                occurrence == packet.occurrence && release == packet.release
            })
            .unwrap();
        let (occurrence, _, handoff) = self.handoffs.remove(position);
        assert_eq!(
            (handoff.source, handoff.original, handoff.at),
            (source, packet.original, packet.at)
        );
        let origin = MixedIngressOriginId(occurrence.0);
        let (handle, (command, request)) = match packet.original.event() {
            Midi1Event::NoteOn { key, velocity } => {
                let submitted = control
                    .submit_onset(
                        origin,
                        bound_scope(self.source_set, source, handoff.raw, packet.original),
                        packet.at,
                        key,
                        velocity,
                    )
                    .unwrap();
                let MixedIngressRequest::Onset {
                    occurrence: handle, ..
                } = submitted.1
                else {
                    unreachable!("an onset submit returns its onset request");
                };
                self.handles.push((occurrence, handle));
                (handle, submitted)
            }
            Midi1Event::KeyRelease { .. } => {
                let position = self
                    .handles
                    .iter()
                    .position(|&(id, _)| id == occurrence)
                    .expect("a lane selects each onset before its release");
                let (_, handle) = self.handles.swap_remove(position);
                // The synchronous lane collected the onset's result before this
                // release; the release does not read it.
                let position = self
                    .onset_results
                    .iter()
                    .position(|&(id, _)| id == occurrence)
                    .expect("the onset's result was collected before its release");
                let (_, _onset) = self.onset_results.swap_remove(position);
                (
                    handle,
                    control.submit_release(origin, handle, packet.at).unwrap(),
                )
            }
            _ => unreachable!("the selected packet is a note edge"),
        };
        audio.service_test_ingress_queue();
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        if let MixedIngressOutcome::Onset(onset) = result.outcome {
            self.onset_results.push((occurrence, onset));
        }
        Some(CombinedResult {
            handoff,
            occurrence,
            handle,
            disposition: MixedDisposition::Result(result.outcome),
        })
    }
}

/// Render one 256-frame callback, so every queued live edge stamped before it drains.
pub(super) fn drain(audio: &mut MixedOneShotAudio) {
    let mut samples = [0.0_f32; 256];
    audio
        .render_private(AudioBlockMut::new(&mut samples, 256, ChannelLayout::Mono).unwrap())
        .unwrap();
}

impl<R: RawBackend> RawStageBridge<R> {
    /// Stop the mixed owner and account for every bridge charge exactly once.
    /// The raw owners are returned with their cells; no raw receipt is settled.
    pub(super) fn tear_down(
        mut self,
        control: MixedOneShotControl,
        audio: MixedOneShotAudio,
    ) -> (BridgeTeardown, R, MixedOneShotTeardown) {
        assert!(
            self.pending_source_bends.iter().all(Option::is_none),
            "source-owned pending bends require joined teardown first"
        );
        let MixedCollection::Ended(ended) = control.collect(audio).unwrap() else {
            panic!("a pending or faulted mixed owner must end at teardown");
        };
        assert!(self.terminal_bends.len() <= 1);
        for terminal in &self.terminal_bends {
            let pending = ended
                .ingress
                .pending_command
                .as_ref()
                .expect("a terminal bend owns the pending command packet");
            assert_eq!(pending.id, terminal.command);
            assert!(matches!(pending.request, MixedIngressRequest::Bend { .. }));
            assert_eq!(
                ended
                    .ingress
                    .terminal_control
                    .as_ref()
                    .expect("a physical push fault retains control custody")
                    .outstanding_commands
                    .iter()
                    .filter(|entry| entry.id == terminal.command)
                    .count(),
                1
            );
        }
        let mut teardown = BridgeTeardown {
            raw_issued: std::mem::take(&mut self.raw_issued),
            unoffered: Vec::new(),
            terminal_bends: std::mem::take(&mut self.terminal_bends),
            reservations: Vec::new(),
            pedal_lifts: Vec::new(),
            staged_pedal_lifts: Vec::new(),
            unstaged_pedals: Vec::new(),
            onsets: Vec::new(),
            refused_onsets: Vec::new(),
            split_pedals: Vec::new(),
        };
        for (lane, source) in self
            .stage
            .lanes
            .iter_mut()
            .zip([Source::First, Source::Second])
        {
            for entry in lane.entries.drain(..) {
                let position = self
                    .handoffs
                    .iter()
                    .position(|&(occurrence, release, _)| {
                        occurrence == entry.packet.occurrence && release == entry.packet.release
                    })
                    .expect("every staged packet has its raw handoff");
                let (_, _, handoff) = self.handoffs.remove(position);
                assert_eq!(handoff.source, source);
                if matches!(
                    entry.packet.original.event(),
                    Midi1Event::Sustain { down: false }
                ) && let Some(position) = self
                    .paired_pedal_lifts
                    .iter()
                    .position(|&(lift, _)| lift == entry.packet.occurrence)
                {
                    let (_, down_raw) = self.paired_pedal_lifts.swap_remove(position);
                    teardown.staged_pedal_lifts.push((handoff.raw, down_raw));
                }
                teardown.unoffered.push(handoff);
            }
            for occurrence in lane.reserved_releases.drain(..) {
                let position = self
                    .staged_onsets
                    .iter()
                    .position(|&(owner, _, id)| owner == source && id == occurrence)
                    .expect("every release reservation names a raw onset");
                let (_, raw, _) = self.staged_onsets.remove(position);
                teardown.reservations.push((source, occurrence, raw));
            }
            for (channel, occurrence) in lane.reserved_pedal_lifts.drain(..) {
                let position = self
                    .pedal_downs
                    .iter()
                    .position(|&(owner, held, id, _)| {
                        (owner, held, id) == (source, channel, occurrence)
                    })
                    .expect("every protected lift names a raw pedal-down");
                teardown
                    .pedal_lifts
                    .push(self.pedal_downs.swap_remove(position));
            }
            for (channel, occurrence) in lane.unstaged_pedal_downs.drain(..) {
                let position = self
                    .unstaged_pedal_downs
                    .iter()
                    .position(|&(owner, held, id, _)| {
                        (owner, held, id) == (source, channel, occurrence)
                    })
                    .expect("every unstaged pedal latch names a raw down");
                teardown
                    .unstaged_pedals
                    .push(self.unstaged_pedal_downs.swap_remove(position));
            }
        }
        for tombstone in self.refused_onsets.drain(..) {
            let reserved = teardown
                .reservations
                .iter()
                .any(|&(source, occurrence, raw)| {
                    (source, occurrence, raw)
                        == (tombstone.source, tombstone.occurrence, tombstone.onset_raw)
                });
            let staged = teardown.unoffered.iter().find(|handoff| {
                handoff.source == tombstone.source
                    && handoff.link == Some(tombstone.onset_raw)
                    && matches!(handoff.original.event(), Midi1Event::KeyRelease { .. })
            });
            let pending = match (reserved, staged) {
                (true, None) => RefusedOnsetPending::ReservedKeyUp,
                (false, Some(handoff)) => RefusedOnsetPending::StagedKeyUp(handoff.raw),
                _ => panic!("one stage charge for each refused onset"),
            };
            teardown.refused_onsets.push((tombstone, pending));
        }
        for latch in self.split_pedals.drain(..) {
            let reserved = teardown
                .pedal_lifts
                .iter()
                .any(|&(source, channel, id, raw)| {
                    (source, channel, id, raw)
                        == (
                            latch.source,
                            latch.channel,
                            latch.occurrence,
                            latch.down_raw,
                        )
                });
            let staged = teardown
                .staged_pedal_lifts
                .iter()
                .find(|&&(lift_raw, down_raw)| {
                    down_raw == latch.down_raw
                        && teardown.unoffered.iter().any(|handoff| {
                            handoff.source == latch.source
                                && handoff.raw == lift_raw
                                && handoff.original.channel() == latch.channel
                                && matches!(
                                    handoff.original.event(),
                                    Midi1Event::Sustain { down: false }
                                )
                        })
                });
            let pending = match (reserved, staged) {
                (true, None) => SplitPedalPending::ReservedLift,
                (false, Some(&(lift_raw, _))) => SplitPedalPending::StagedLift(lift_raw),
                _ => panic!("one stage lift charge for each split pedal down"),
            };
            teardown.split_pedals.push((latch, pending));
        }
        assert!(
            self.handoffs.is_empty()
                && self.staged_onsets.is_empty()
                && self.pedal_downs.is_empty()
                && self.paired_pedal_lifts.is_empty()
                && self.unstaged_pedal_downs.is_empty()
                && self.split_pedals.is_empty()
                && self.terminal_bends.is_empty()
        );
        for (occurrence, result) in self.onset_results.drain(..) {
            let state = match result {
                Ok(identity) => OnsetAtTeardown::Live {
                    identity,
                    location: locate_onset(&ended, identity),
                },
                Err(refusal) => OnsetAtTeardown::Refused(refusal),
            };
            teardown.onsets.push((occurrence, state));
        }
        (teardown, self.sources, *ended)
    }
}
