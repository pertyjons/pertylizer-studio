//! The bounded source stage model.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Source {
    First,
    Second,
}

impl Source {
    pub(super) const fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
        }
    }

    pub(super) const fn bound(self) -> MixedBoundSource {
        match self {
            Self::First => MixedBoundSource::First,
            Self::Second => MixedBoundSource::Second,
        }
    }
}

/// The private raw bridge maps each source and MIDI channel to one live scope.
pub(super) fn source_scope(source: Source, original: Midi1Input) -> MixedLiveScope {
    let owner = match source {
        Source::First => MixedLiveSource::new(1),
        Source::Second => MixedLiveSource::new(2),
    };
    MixedLiveScope::new(owner, original.channel())
}

pub(super) fn bound_scope(
    source_set: MixedSourceSet,
    source: Source,
    raw: InputEventId,
    original: Midi1Input,
) -> MixedLiveScope {
    let bound = source_set
        .resolve(raw.generation())
        .expect("a raw ID belongs to the admitted source set");
    assert_eq!(bound, source.bound());
    MixedLiveScope::new(MixedLiveSource::new(bound.ordinal()), original.channel())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Occurrence(pub(super) u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Packet {
    pub(super) occurrence: Occurrence,
    pub(super) original: Midi1Input,
    pub(super) at: SampleTime,
    pub(super) release: bool,
}

pub(super) struct Entry {
    pub(super) packet: Packet,
    frontier_after: Option<SampleTime>,
}

#[derive(Default)]
pub(super) struct Lane {
    pub(super) entries: VecDeque<Entry>,
    pub(super) reserved_releases: Vec<Occurrence>,
    pub(super) reserved_pedal_lifts: Vec<(MidiChannel, Occurrence)>,
    pub(super) unstaged_pedal_downs: Vec<(MidiChannel, Occurrence)>,
    pub(super) frontier: Option<SampleTime>,
    pub(super) last_offered: Option<SampleTime>,
}

impl Lane {
    fn reserved_count(&self) -> usize {
        self.reserved_releases.len() + self.reserved_pedal_lifts.len()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum StagePedalCharge {
    ReservedLift,
    RedeemedLift(Occurrence),
    Ordinary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum StageRefusal {
    Order,
    NoPacketCredit,
    NoReleaseReservation,
    UnstagedPedal(Occurrence),
}

/// Each source owns packet cells independently; a frontier is attached to the
/// preceding packet or kept in the empty lane, so it spends no packet cell.
pub(super) struct Stage {
    pub(super) lanes: [Lane; 2],
    pub(super) cells_per_source: usize,
}

impl Stage {
    pub(super) fn new(cells_per_source: usize) -> Self {
        assert!(cells_per_source >= 2);
        Self {
            lanes: [Lane::default(), Lane::default()],
            cells_per_source,
        }
    }

    pub(super) fn onset(&mut self, source: Source, packet: Packet) -> Result<(), StageRefusal> {
        assert!(!packet.release);
        let lane = &mut self.lanes[source.index()];
        if lane.last_offered.is_some_and(|last| packet.at < last) {
            return Err(StageRefusal::Order);
        }
        // The second cell is held until this onset's release enters the lane.
        if lane.entries.len() + lane.reserved_count() + 2 > self.cells_per_source {
            return Err(StageRefusal::NoPacketCredit);
        }
        lane.last_offered = Some(packet.at);
        lane.reserved_releases.push(packet.occurrence);
        lane.entries.push_back(Entry {
            packet,
            frontier_after: None,
        });
        Ok(())
    }

    pub(super) fn release(&mut self, source: Source, packet: Packet) -> Result<(), StageRefusal> {
        assert!(packet.release);
        let lane = &mut self.lanes[source.index()];
        if lane.last_offered.is_some_and(|last| packet.at < last) {
            return Err(StageRefusal::Order);
        }
        let Some(position) = lane
            .reserved_releases
            .iter()
            .position(|id| *id == packet.occurrence)
        else {
            return Err(StageRefusal::NoReleaseReservation);
        };
        lane.reserved_releases.swap_remove(position);
        lane.last_offered = Some(packet.at);
        lane.entries.push_back(Entry {
            packet,
            frontier_after: None,
        });
        assert!(lane.entries.len() + lane.reserved_count() <= self.cells_per_source);
        Ok(())
    }

    /// An effective source pedal-down holds its own cell and one future lift
    /// cell. A raw lift redeems that stage reservation independently of its
    /// eventual mixed result. Repeated edges use an ordinary cell.
    pub(super) fn pedal(
        &mut self,
        source: Source,
        packet: Packet,
    ) -> Result<StagePedalCharge, StageRefusal> {
        assert!(!packet.release);
        let Midi1Event::Sustain { down } = packet.original.event() else {
            panic!("a pedal stage entry carries a sustain edge");
        };
        let lane = &mut self.lanes[source.index()];
        if lane.last_offered.is_some_and(|last| packet.at < last) {
            return Err(StageRefusal::Order);
        }
        let channel = packet.original.channel();
        if let Some(index) = lane
            .unstaged_pedal_downs
            .iter()
            .position(|(held, _)| *held == channel)
        {
            lane.last_offered = Some(packet.at);
            let down_occurrence = if down {
                lane.unstaged_pedal_downs[index].1
            } else {
                lane.unstaged_pedal_downs.swap_remove(index).1
            };
            return Err(StageRefusal::UnstagedPedal(down_occurrence));
        }
        let reserved = lane
            .reserved_pedal_lifts
            .iter()
            .position(|(held, _)| *held == channel);
        let new_cells = match (down, reserved) {
            (true, None) => 2,
            (false, Some(_)) => 0,
            _ => 1,
        };
        if lane.entries.len() + lane.reserved_count() + new_cells > self.cells_per_source {
            if down && reserved.is_none() {
                lane.unstaged_pedal_downs.push((channel, packet.occurrence));
                lane.last_offered = Some(packet.at);
            }
            return Err(StageRefusal::NoPacketCredit);
        }
        let charge = match (down, reserved) {
            (true, None) => {
                lane.reserved_pedal_lifts.push((channel, packet.occurrence));
                StagePedalCharge::ReservedLift
            }
            (false, Some(index)) => {
                let (_, down_occurrence) = lane.reserved_pedal_lifts.swap_remove(index);
                StagePedalCharge::RedeemedLift(down_occurrence)
            }
            _ => StagePedalCharge::Ordinary,
        };
        lane.last_offered = Some(packet.at);
        lane.entries.push_back(Entry {
            packet,
            frontier_after: None,
        });
        assert!(lane.entries.len() + lane.reserved_count() <= self.cells_per_source);
        Ok(charge)
    }

    /// A bend opens no occurrence, so it needs only its own packet cell.
    pub(super) fn bend(&mut self, source: Source, packet: Packet) -> Result<(), StageRefusal> {
        assert!(!packet.release && matches!(packet.original.event(), Midi1Event::PitchBend { .. }));
        let lane = &mut self.lanes[source.index()];
        if lane.last_offered.is_some_and(|last| packet.at < last) {
            return Err(StageRefusal::Order);
        }
        if lane.entries.len() + lane.reserved_count() >= self.cells_per_source {
            return Err(StageRefusal::NoPacketCredit);
        }
        lane.last_offered = Some(packet.at);
        lane.entries.push_back(Entry {
            packet,
            frontier_after: None,
        });
        Ok(())
    }

    pub(super) fn frontier(&mut self, source: Source, at: SampleTime) -> Result<(), StageRefusal> {
        let lane = &mut self.lanes[source.index()];
        if lane.last_offered.is_some_and(|last| at <= last) {
            return Err(StageRefusal::Order);
        }
        lane.last_offered = Some(at);
        if let Some(tail) = lane.entries.back_mut() {
            tail.frontier_after = Some(at);
        } else {
            lane.frontier = Some(at);
        }
        Ok(())
    }

    pub(super) fn next(&self) -> Option<Source> {
        let first = self.lanes[0].entries.front().map(|entry| entry.packet.at);
        let second = self.lanes[1].entries.front().map(|entry| entry.packet.at);
        match (first, second) {
            (Some(left), Some(right)) => Some(if left <= right {
                Source::First
            } else {
                Source::Second
            }),
            (Some(left), None)
                if self.lanes[1]
                    .frontier
                    .is_some_and(|frontier| frontier > left) =>
            {
                Some(Source::First)
            }
            (None, Some(right))
                if self.lanes[0]
                    .frontier
                    .is_some_and(|frontier| frontier > right) =>
            {
                Some(Source::Second)
            }
            _ => None,
        }
    }

    /// The time-ordered head, which stays staged until its consumer accepts it.
    pub(super) fn peek_next(&self) -> Option<(Source, Packet)> {
        let source = self.next()?;
        let entry = self.lanes[source.index()].entries.front()?;
        Some((source, entry.packet))
    }

    /// Remove the head [`Self::peek_next`] returned, once its consumer accepted it.
    pub(super) fn commit_next(&mut self, source: Source, packet: Packet) {
        assert_eq!(
            self.peek_next(),
            Some((source, packet)),
            "only the selected head is committed"
        );
        let lane = &mut self.lanes[source.index()];
        let entry = lane
            .entries
            .pop_front()
            .expect("the selected head is staged");
        if let Some(frontier) = entry.frontier_after {
            lane.frontier = Some(frontier);
        }
    }

    pub(super) fn pop_next(&mut self) -> Option<(Source, Packet)> {
        let (source, packet) = self.peek_next()?;
        self.commit_next(source, packet);
        Some((source, packet))
    }

    pub(super) fn pressure(&self, source: Source) -> (usize, usize) {
        let lane = &self.lanes[source.index()];
        (lane.entries.len(), lane.reserved_count())
    }
}
