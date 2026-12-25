//! The bend bridge and its source ring.
use super::*;

/// The fixture owns both endpoints, but packets cross an actual bounded SPSC
/// source ring before raw admission. A refused head stays in that ring.
pub(super) struct BendSourceRing {
    writer: SourceQueueWriter<Packet>,
    reader: SourceQueueReader<Packet>,
    last_sent: Option<SampleTime>,
}

impl BendSourceRing {
    fn new() -> Self {
        let (writer, reader) = SourceQueueWriter::prepare(32);
        Self {
            writer,
            reader,
            last_sent: None,
        }
    }

    fn send(&mut self, packet: Packet) -> Result<(), Packet> {
        assert!(self.last_sent.is_none_or(|last| last <= packet.at));
        self.writer.try_push(packet)?;
        self.last_sent = Some(packet.at);
        Ok(())
    }

    pub(super) fn peek(&self) -> Option<Packet> {
        self.reader.peek()
    }

    fn commit(&mut self, expected: Packet) {
        assert_eq!(self.reader.commit_exact(expected), Ok(expected));
    }

    pub(super) fn len(&self) -> usize {
        self.reader.occupied_len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.reader.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BendPumpRefusal {
    AwaitRaw(InputError),
    RawPreflight(InputError),
    RawOffer(InputError),
    Stage(StageRefusal),
}

pub(super) struct BendBridge<R = [RawSource; 2]> {
    pub(super) raw: R,
    pub(super) source_set: MixedSourceSet,
    pub(super) source_heads: [BendSourceRing; 2],
    pub(super) raw_pending: [Option<RawHandoff>; 2],
    pub(super) raw_issued: Vec<(Source, InputEventId)>,
    pub(super) staged: Vec<(Occurrence, RawHandoff)>,
    pub(super) terminal_bends: Vec<TerminalBendSubmission>,
    pub(super) stage: Stage,
    pub(super) next_occurrence: u64,
}

impl BendBridge {
    pub(super) fn new(cells_per_source: usize) -> Self {
        Self::with_raw_cells(cells_per_source, 128)
    }

    pub(super) fn with_raw_cells(cells_per_source: usize, raw_cells: u32) -> Self {
        Self::with_raw(
            cells_per_source,
            [
                raw_source_with_cells(0, raw_cells),
                raw_source_with_cells(1, raw_cells),
            ],
        )
    }

    pub(super) fn scope(source: Source) -> MixedLiveScope {
        source_scope(source, input(0xe0, 0, 64))
    }
}

impl<R: RawBackend> BendBridge<R> {
    pub(super) fn with_raw(cells_per_source: usize, raw: R) -> Self {
        let source_set = MixedSourceSet::prepare(
            raw.generation(Source::First),
            raw.generation(Source::Second),
        )
        .expect("the bend bridge requires two distinct raw connections");
        Self {
            raw,
            source_set,
            source_heads: [BendSourceRing::new(), BendSourceRing::new()],
            raw_pending: [None, None],
            raw_issued: Vec::new(),
            staged: Vec::new(),
            terminal_bends: Vec::new(),
            stage: Stage::new(cells_per_source),
            next_occurrence: 1,
        }
    }

    pub(super) fn enqueue(&mut self, source: Source, at: u64, original: Midi1Input) -> Occurrence {
        self.try_enqueue(source, at, original)
            .expect("source ring has a free cell")
    }

    pub(super) fn try_enqueue(
        &mut self,
        source: Source,
        at: u64,
        original: Midi1Input,
    ) -> Result<Occurrence, Packet> {
        assert!(matches!(original.event(), Midi1Event::PitchBend { .. }));
        let heads = &mut self.source_heads[source.index()];
        let occurrence = Occurrence(self.next_occurrence);
        let packet = Packet {
            occurrence,
            original,
            at: SampleTime::new(at),
            release: false,
        };
        heads.send(packet)?;
        self.next_occurrence += 1;
        Ok(occurrence)
    }

    /// Raw acceptance is remembered even when the stage refuses its packet.
    pub(super) fn pump(&mut self, source: Source) -> Result<Option<RawHandoff>, BendPumpRefusal> {
        let index = source.index();
        let Some(packet) = self.source_heads[index].peek() else {
            return Ok(None);
        };
        if self.raw_pending[index].is_none() {
            match self.raw.preflight(source, packet.at, packet.original) {
                Ok(InputCustodyPreflight::Admit) => {}
                Ok(InputCustodyPreflight::Await(error)) => {
                    return Err(BendPumpRefusal::AwaitRaw(error));
                }
                Err(error) => return Err(BendPumpRefusal::RawPreflight(error)),
            }
            // This bridge has exclusive mutable custody of the raw owner across
            // preflight and offer. No other source can spend this observed room.
            let raw = self
                .raw
                .offer(source, packet.at, packet.original)
                .map_err(BendPumpRefusal::RawOffer)?;
            assert_eq!(
                self.source_set.resolve(raw.generation()),
                Ok(source.bound())
            );
            self.raw_issued.push((source, raw));
            self.raw_pending[index] = Some(RawHandoff {
                source,
                raw,
                link: None,
                original: packet.original,
                at: packet.at,
            });
        }
        let pending = self.raw_pending[index].expect("raw handoff remains in bridge custody");
        assert_eq!(
            (pending.source, pending.original, pending.at),
            (source, packet.original, packet.at)
        );
        self.stage
            .bend(source, packet)
            .map_err(BendPumpRefusal::Stage)?;
        let handoff = self.raw_pending[index].take().unwrap();
        self.staged.push((packet.occurrence, handoff));
        self.source_heads[index].commit(packet);
        Ok(Some(handoff))
    }

    pub(super) fn frontier(&mut self, source: Source, at: u64) {
        assert!(self.source_heads[source.index()].is_empty());
        assert!(self.raw_pending[source.index()].is_none());
        let frontier = self.raw.frontier(source, SampleTime::new(at));
        assert_eq!(
            self.source_set.resolve(frontier.generation()),
            Ok(source.bound())
        );
        assert_eq!(self.raw.matched_onset(source, frontier), Ok(None));
        self.stage.frontier(source, SampleTime::new(at)).unwrap();
    }

    /// Pre-mint refusals retain stage custody. A failed physical push has a
    /// minted command, so the handoff moves into terminal bridge custody.
    pub(super) fn submit_next(
        &mut self,
        control: &mut MixedOneShotControl,
    ) -> Result<
        Option<(
            Occurrence,
            RawHandoff,
            super::super::super::MixedIngressCommandId,
            MixedIngressRequest,
        )>,
        MixedBendSubmitError,
    > {
        let Some((source, packet)) = self.stage.peek_next() else {
            return Ok(None);
        };
        let Midi1Event::PitchBend { value } = packet.original.event() else {
            panic!("bend stage contains only bends");
        };
        let cents = Cents::new(value.as_f32() * 200.0).unwrap();
        let position = self
            .staged
            .iter()
            .position(|(occurrence, handoff)| {
                *occurrence == packet.occurrence && handoff.source == source
            })
            .expect("a selected bend keeps its raw handoff");
        let raw = self.staged[position].1.raw;
        let origin = MixedIngressOriginId(packet.occurrence.0);
        let scope = bound_scope(self.source_set, source, raw, packet.original);
        let (command, request) = match control.submit_bend(origin, scope, packet.at, cents) {
            Ok(submitted) => submitted,
            Err(MixedBendSubmitError::PhysicalPush) => {
                let pending = control
                    .ingress_command_pending
                    .as_ref()
                    .expect("the failed physical push keeps its minted packet");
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
                self.stage.commit_next(source, packet);
                let (_, handoff) = self.staged.remove(position);
                self.terminal_bends.push(TerminalBendSubmission {
                    occurrence: packet.occurrence,
                    handoff,
                    command,
                });
                return Err(MixedBendSubmitError::PhysicalPush);
            }
            Err(error) => return Err(error),
        };
        self.stage.commit_next(source, packet);
        let (_, handoff) = self.staged.remove(position);
        Ok(Some((packet.occurrence, handoff, command, request)))
    }

    pub(super) fn service(
        &mut self,
        control: &mut MixedOneShotControl,
        audio: &mut MixedOneShotAudio,
    ) -> Result<Option<(Occurrence, RawHandoff, MixedIngressOutcome)>, MixedBendSubmitError> {
        let Some((occurrence, handoff, command, request)) = self.submit_next(control)? else {
            return Ok(None);
        };
        audio.service_test_ingress_queue();
        let result = control.collect_ingress_result().unwrap();
        assert_eq!((result.id, result.request), (command, request));
        Ok(Some((occurrence, handoff, result.outcome)))
    }
}

pub(super) fn queued_bends(audio: &MixedOneShotAudio) -> Vec<(SampleTime, Cents)> {
    let mut queue = vec![None; audio.test_ingress.queue_capacity()];
    let len = audio.test_ingress.copy_queue_for_test(&mut queue).unwrap();
    queue
        .into_iter()
        .take(len)
        .flatten()
        .filter_map(|(event, _)| match event.payload() {
            EventPayload::Bend { cents, .. } => Some((event.envelope().time(), cents)),
            _ => None,
        })
        .collect()
}
