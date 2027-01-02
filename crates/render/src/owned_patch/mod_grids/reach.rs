//! Answers what a Mod Grid can change or listen to without compiling the project.
use super::{size::target_slot_count, *};
use crate::owned_patch::{driven, lower::active_nodes, modulation};
use perty_project::{
    document::InstrumentInstance,
    graph::GraphNode,
    identity::{BusId, InstrumentId},
    mod_matrix::ModMatrixPosition,
};
use std::collections::BTreeSet;

/// The parts of one project that sound in its arrangement. Asking about a target
/// or an audio tap gives the refusal that compiling the arrangement would give.
#[must_use]
pub struct ModGridReach<'a> {
    snapshot: &'a ProjectSnapshot,
    instruments: BTreeSet<InstrumentId>,
    nodes: BTreeSet<NodeId>,
    /// The rows of Mod Matrices, which play one by one.
    rows: BTreeSet<(NodeId, ModMatrixPosition)>,
}

impl<'a> ModGridReach<'a> {
    /// `placed` holds the tracks with a clip that plays.
    pub(in crate::owned_patch) fn new(
        snapshot: &'a ProjectSnapshot,
        placed: &BTreeSet<TrackId>,
        limits: &NativeLimits,
    ) -> Self {
        let data = snapshot.document().data();
        let instruments: BTreeSet<_> = data
            .tracks
            .iter()
            .filter_map(|track| match track {
                Track::Instrument(track) if placed.contains(&track.id) => track.instrument,
                _ => None,
            })
            .collect();
        let mut nodes: BTreeSet<_> = data
            .returns
            .iter()
            .flat_map(|bus| bus.effects.active_ids())
            .chain(data.master.effects.active_ids())
            .collect();
        let mut rows = BTreeSet::new();
        for instrument in &data.instruments {
            if instruments.contains(&instrument.id) {
                nodes.extend(instrument.channel.inserts.active_ids());
                // A patch that cannot be lowered has no module that plays.
                let heard = audible(snapshot, instrument, limits).unwrap_or_default();
                nodes.extend(heard.nodes);
                rows.extend(heard.rows);
            }
        }
        Self {
            snapshot,
            instruments,
            nodes,
            rows,
        }
    }

    /// Why `target` cannot be played from `grid`. A relative target is asked for
    /// every assigned track, so a grid without tracks has nothing to refuse there.
    #[must_use]
    pub fn target(
        &self,
        grid: &ModGridDefinition,
        target: &ModGridTarget,
    ) -> Option<ModGridRefusal> {
        match target {
            ModGridTarget::Absolute(_) => self.resolve(target, None),
            ModGridTarget::Relative(_) => {
                invocations(grid).find_map(|track| self.resolve(target, track))
            }
        }
    }

    fn resolve(&self, target: &ModGridTarget, track: Option<TrackId>) -> Option<ModGridRefusal> {
        match target_slot_count(self.snapshot, target, track) {
            Err(LowerError::Refused(refusal)) => return Some(refusal),
            Err(LowerError::Fault(_)) => return Some(ModGridRefusal::Destination),
            Ok(_) => {}
        }
        let (owner, parameter) = match target {
            ModGridTarget::Absolute(target) => (target.owner.clone(), Some(&target.parameter)),
            ModGridTarget::Relative(_) => (TargetOwner::Track(track?), None),
        };
        let plays = match owner {
            TargetOwner::Track(id) => {
                let Some(instrument) = self.track_instrument(id) else {
                    return Some(ModGridRefusal::NotInstrumentTrack);
                };
                instrument.is_some_and(|id| self.instruments.contains(&id))
            }
            TargetOwner::Channel(id) => self.plays(|instrument| instrument.channel.id == id),
            TargetOwner::Instance(id) => self.instruments.contains(&id),
            TargetOwner::Patch(id) => self.plays(|instrument| instrument.patch.id == id),
            TargetOwner::Bus(_) => true,
            TargetOwner::Node(id) => self.module(id, parameter),
        };
        (!plays).then_some(ModGridRefusal::Destination)
    }

    /// Whether a module plays, or the row of a Mod Matrix that the parameter belongs to.
    fn module(&self, id: NodeId, parameter: Option<&ParameterSelector>) -> bool {
        let mut nodes = self.snapshot.document().data().dsp_nodes();
        let node = nodes.find(|node| node.id == id);
        match (node.zip(parameter)).and_then(|(node, of)| driven::row(&node.definition, of)) {
            Some(row) => self.rows.contains(&(id, row)),
            None => self.nodes.contains(&id),
        }
    }

    /// Why a grid cannot listen at `source`.
    #[must_use]
    pub fn tap(&self, source: &ModGridAudioTap) -> Option<ModGridRefusal> {
        let plays = match source {
            ModGridAudioTap::TrackSourceChannel { track, .. } => self
                .track_instrument(*track)
                .flatten()
                .is_some_and(|id| self.instruments.contains(&id)),
            ModGridAudioTap::Point(tap) => match tap.owner {
                AudioTapOwner::Channel(id) => self.plays(|instrument| instrument.channel.id == id),
                AudioTapOwner::Bus(_) => true,
            },
        };
        (!plays).then_some(ModGridRefusal::TapSource)
    }

    /// The instrument of an instrument track, or none for another kind of track.
    fn track_instrument(&self, id: TrackId) -> Option<Option<InstrumentId>> {
        let tracks = &self.snapshot.document().data().tracks;
        tracks.iter().find_map(|track| match track {
            Track::Instrument(track) if track.id == id => Some(track.instrument),
            _ => None,
        })
    }

    fn plays(&self, is: impl Fn(&InstrumentInstance) -> bool) -> bool {
        let instruments = &self.snapshot.document().data().instruments;
        (instruments.iter()).any(|entry| is(entry) && self.instruments.contains(&entry.id))
    }
}

/// A strip in the Mixer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixChannel {
    Track(TrackId),
    Return(BusId),
    Master,
}

/// The strips whose sound `target` changes when `grid` runs, each named once: every
/// assigned track for a relative target, and every track of an instrument for
/// anything inside it.
#[must_use]
pub fn mod_grid_channels(
    snapshot: &ProjectSnapshot,
    grid: &ModGridDefinition,
    target: &ModGridTarget,
) -> Vec<MixChannel> {
    let data = snapshot.document().data();
    let of = |is: &dyn Fn(&InstrumentInstance) -> bool| -> Vec<_> {
        let instrument = data.instruments.iter().find(|entry| is(entry));
        data.tracks
            .iter()
            .filter_map(|track| match track {
                Track::Instrument(track)
                    if instrument.is_some_and(|entry| track.instrument == Some(entry.id)) =>
                {
                    Some(MixChannel::Track(track.id))
                }
                _ => None,
            })
            .collect()
    };
    let owner = match target {
        ModGridTarget::Relative(_) => {
            let mut seen = BTreeSet::new();
            return invocations(grid)
                .flatten()
                .filter(|track| seen.insert(*track))
                .map(MixChannel::Track)
                .collect();
        }
        ModGridTarget::Absolute(target) => &target.owner,
    };
    let holds = |nodes: &[GraphNode], id: NodeId| nodes.iter().any(|node| node.id == id);
    match owner {
        TargetOwner::Track(id) => vec![MixChannel::Track(*id)],
        TargetOwner::Channel(id) => of(&|entry| entry.channel.id == *id),
        TargetOwner::Instance(id) => of(&|entry| entry.id == *id),
        TargetOwner::Patch(id) => of(&|entry| entry.patch.id == *id),
        TargetOwner::Bus(id) if *id == data.master.id => vec![MixChannel::Master],
        TargetOwner::Bus(id) => vec![MixChannel::Return(*id)],
        TargetOwner::Node(id) if data.master.effects.node(*id).is_some() => {
            vec![MixChannel::Master]
        }
        TargetOwner::Node(id) => (data.returns.iter())
            .find(|bus| bus.effects.node(*id).is_some())
            .map_or_else(
                || {
                    of(&|entry| {
                        holds(&entry.patch.graph.nodes, *id)
                            || entry.channel.inserts.node(*id).is_some()
                    })
                },
                |bus| vec![MixChannel::Return(bus.id)],
            ),
    }
}

/// What the output of a patch hears, by cable or by modulation.
fn audible(
    snapshot: &ProjectSnapshot,
    instrument: &InstrumentInstance,
    limits: &NativeLimits,
) -> Result<modulation::Audible> {
    let graph = &instrument.patch.graph;
    let (_, audible) = modulation::routes(
        graph,
        &active_nodes(graph, limits)?,
        namespace(snapshot),
        limits,
        EdgeCount::NONE,
        &mut modulation::BrokenRows::default(),
    )?;
    Ok(audible)
}
