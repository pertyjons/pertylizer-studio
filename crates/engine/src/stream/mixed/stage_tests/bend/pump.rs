//! Pump concrete source bends and notes.
use super::*;

/// Feed the actual producer's validated head into the existing private raw,
/// stage and command fixture. The original observation reaches raw unchanged.
pub(super) fn pump_concrete_bend(
    bridge: &mut BendBridge<SerialRaw>,
    inbox: &mut SourceInbox,
    pending_head: &mut Option<SourceHandoff>,
) -> Result<Option<(SourceHandoff, RawHandoff)>, BendPumpRefusal> {
    assert!(
        inbox.unresolved_failure().is_none(),
        "producer failure must be resolved before servicing a source head"
    );
    let Some(head) = inbox.peek_handoff() else {
        return Ok(None);
    };
    let InputObservation::Message {
        tick,
        arrival,
        input: original,
    } = head.observation()
    else {
        panic!("concrete bend fixture contains only messages");
    };
    assert!(matches!(original.event(), Midi1Event::PitchBend { .. }));
    let source = Source::First;
    if bridge.raw_pending[0].is_none() {
        assert!(pending_head.is_none());
        let generation = bridge.raw.generations[0];
        let preflight = bridge
            .raw
            .owner
            .input(generation)
            .unwrap()
            .preflight_observation_custody(generation, head.observation())
            .map_err(BendPumpRefusal::RawPreflight)?;
        if let InputCustodyPreflight::Await(error) = preflight {
            return Err(BendPumpRefusal::AwaitRaw(error));
        }
        let raw = bridge
            .raw
            .owner
            .offer_message(generation, tick, arrival, original)
            .map_err(raw_admission)
            .map_err(BendPumpRefusal::RawOffer)?;
        assert_eq!(
            bridge.source_set.resolve(raw.generation()),
            Ok(source.bound())
        );
        bridge.raw_issued.push((source, raw));
        bridge.raw_pending[0] = Some(RawHandoff {
            source,
            raw,
            link: None,
            original,
            at: head.stamp().mapped_at(),
        });
        *pending_head = Some(head);
    } else {
        assert_eq!(*pending_head, Some(head));
        let pending = bridge.raw_pending[0].unwrap();
        assert_eq!(
            (pending.source, pending.original, pending.at),
            (source, original, head.stamp().mapped_at())
        );
    }
    let packet = Packet {
        occurrence: Occurrence(head.stamp().queue().serial()),
        original,
        at: head.stamp().mapped_at(),
        release: false,
    };
    bridge
        .stage
        .bend(source, packet)
        .map_err(BendPumpRefusal::Stage)?;
    assert_eq!(inbox.commit_handoff(head), Ok(head));
    assert_eq!(pending_head.take(), Some(head));
    let pending = bridge.raw_pending[0].take().unwrap();
    bridge.staged.push((packet.occurrence, pending));
    Ok(Some((head, pending)))
}

/// Move a source head through raw admission into the bounded note stage. This
/// fixture uses a 1:1 clock and equal tick, arrival and mapped frame stamps.
/// The source place is released only after the stage takes the packet.
pub(super) fn pump_concrete_note<R: RawBackend>(
    bridge: &mut RawStageBridge<R>,
    inbox: &mut SourceInbox,
) -> (SourceHandoff, Occurrence) {
    assert!(inbox.unresolved_failure().is_none());
    let head = inbox.peek_handoff().expect("source head");
    let InputObservation::Message {
        tick,
        arrival,
        input: original,
    } = head.observation()
    else {
        panic!("note fixture contains only messages");
    };
    let mapped = head.stamp().mapped_at();
    assert_eq!(tick, InputTick::new(mapped.as_u64()));
    assert_eq!(arrival, mapped);
    let occurrence = bridge
        .offer(Source::First, mapped.as_u64(), original)
        .expect("raw owner and stage accept source head");
    assert_eq!(inbox.commit_handoff(head), Ok(head));
    (head, occurrence)
}

#[derive(Debug, PartialEq)]
pub(super) enum MixedSourceStep {
    Staged(SourceHandoff, Occurrence),
    Frontier(SourceHandoff),
    AwaitRaw(SourceHandoff, InputError),
    AwaitStage(SourceHandoff, RawHandoff),
    Split(SourceHandoff, BridgeRefused),
}

#[derive(Debug, PartialEq)]
pub(super) struct PendingBendCancellation {
    pub(super) source: SourceHandoff,
    pub(super) raw: RawHandoff,
}

/// Joined shutdown names the source packet and its one raw admission before
/// the mixed owner tears down. The raw owner still settles its own receipt.
pub(super) fn cancel_pending_source_bend<R: RawBackend>(
    bridge: &mut RawStageBridge<R>,
    pending: &mut Option<(SourceHandoff, RawHandoff)>,
) -> Option<PendingBendCancellation> {
    let (source, raw) = pending.take()?;
    assert!(matches!(raw.original.event(), Midi1Event::PitchBend { .. }));
    assert_eq!(
        bridge.pending_source_bends[raw.source.index()],
        Some(raw.raw)
    );
    bridge.pending_source_bends[raw.source.index()] = None;
    Some(PendingBendCancellation { source, raw })
}

/// A raw-admitted bend leaves the source ring and may wait in one source-owned
/// slot. A younger head makes a still-full bend terminally split only when no
/// stage head is selected for service. A stage-full onset cannot use this wait
/// slot: its required key-up place may be held by an earlier onset whose key-up
/// is behind it in source order. The refused onset and its linked key-up receive
/// terminal sound splits with their original raw handoffs. Raw admission faults
/// are not split.
pub(super) fn pump_concrete_mixed_for_source<R: RawBackend>(
    bridge: &mut RawStageBridge<R>,
    inbox: &mut SourceInbox,
    pending: &mut Option<(SourceHandoff, RawHandoff)>,
    source: Source,
) -> Option<MixedSourceStep> {
    assert!(inbox.unresolved_failure().is_none());
    assert_eq!(inbox.generation(), bridge.sources.generation(source));
    let index = source.index();
    if let Some((held_head, handoff)) = pending.take() {
        assert_eq!(handoff.source, source);
        assert_eq!(bridge.pending_source_bends[index], Some(handoff.raw));
        bridge.pending_source_bends[index] = None;
        return Some(match bridge.stage_handoff(handoff) {
            Ok(occurrence) => MixedSourceStep::Staged(held_head, occurrence),
            Err(
                refusal @ BridgeRefused::Lane {
                    reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
                    ..
                },
            ) if matches!(handoff.original.event(), Midi1Event::PitchBend { .. }) => {
                if inbox.peek_handoff().is_some() && bridge.stage.peek_next().is_none() {
                    MixedSourceStep::Split(held_head, refusal)
                } else {
                    *pending = Some((held_head, handoff));
                    bridge.pending_source_bends[index] = Some(handoff.raw);
                    MixedSourceStep::AwaitStage(held_head, handoff)
                }
            }
            Err(refusal) => MixedSourceStep::Split(held_head, refusal),
        });
    }
    let head = inbox.peek_handoff()?;
    assert!(bridge.pending_source_bends[index].is_none());
    let at = head.stamp().mapped_at();
    let (tick, arrival, original) = match head.observation() {
        InputObservation::Frontier { tick } => {
            assert_eq!(tick, InputTick::new(at.as_u64()));
            bridge.frontier(source, at.as_u64());
            assert_eq!(inbox.commit_handoff(head), Ok(head));
            return Some(MixedSourceStep::Frontier(head));
        }
        InputObservation::Message {
            tick,
            arrival,
            input,
        } => (tick, arrival, input),
    };
    assert_eq!((tick, arrival), (InputTick::new(at.as_u64()), at));
    match bridge.sources.preflight(source, at, original) {
        Ok(InputCustodyPreflight::Admit) => {}
        Ok(InputCustodyPreflight::Await(error)) => {
            return Some(MixedSourceStep::AwaitRaw(head, error));
        }
        Err(error) => panic!("raw preflight requires a terminal host fault: {error}"),
    }
    let handoff = match bridge.admit_raw(source, at, original) {
        Ok(handoff) => handoff,
        Err(refusal) => panic!("raw admission requires a terminal host fault: {refusal:?}"),
    };
    match bridge.stage_handoff(handoff) {
        Ok(occurrence) => {
            assert_eq!(inbox.commit_handoff(head), Ok(head));
            *pending = None;
            Some(MixedSourceStep::Staged(head, occurrence))
        }
        Err(BridgeRefused::Lane {
            reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
            ..
        }) if matches!(original.event(), Midi1Event::PitchBend { .. }) => {
            assert_eq!(inbox.commit_handoff(head), Ok(head));
            if inbox.peek_handoff().is_some() && bridge.stage.peek_next().is_none() {
                Some(MixedSourceStep::Split(
                    head,
                    BridgeRefused::Lane {
                        handoff,
                        reason: LaneRefusal::Stage(StageRefusal::NoPacketCredit),
                    },
                ))
            } else {
                *pending = Some((head, handoff));
                bridge.pending_source_bends[index] = Some(handoff.raw);
                Some(MixedSourceStep::AwaitStage(head, handoff))
            }
        }
        Err(refusal) => {
            assert_eq!(inbox.commit_handoff(head), Ok(head));
            *pending = None;
            Some(MixedSourceStep::Split(head, refusal))
        }
    }
}

pub(super) fn pump_concrete_mixed<R: RawBackend>(
    bridge: &mut RawStageBridge<R>,
    inbox: &mut SourceInbox,
    pending: &mut Option<(SourceHandoff, RawHandoff)>,
) -> Option<MixedSourceStep> {
    pump_concrete_mixed_for_source(bridge, inbox, pending, Source::First)
}
