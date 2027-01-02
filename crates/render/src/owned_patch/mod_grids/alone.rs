//! What Mod Grids do when one instrument plays alone, for a key or a loop.
//!
//! Such a plan has the instrument and the master, but no other tracks and no returns.
//! What a grid does there is left out without a message, because it is not missed.
use super::*;
use perty_project::document::{InstrumentInstance, InstrumentTrack, ProjectCandidate};

pub(in super::super) struct Alone<'a> {
    data: &'a ProjectCandidate,
    instrument: &'a InstrumentInstance,
    track: Option<&'a InstrumentTrack>,
}

impl<'a> Alone<'a> {
    pub(in super::super) fn new(
        data: &'a ProjectCandidate,
        instrument: &'a InstrumentInstance,
    ) -> Self {
        let mut tracks = data.tracks.iter().filter_map(|track| match track {
            Track::Instrument(track) if track.instrument == Some(instrument.id) => Some(track),
            _ => None,
        });
        Self {
            data,
            instrument,
            track: tracks.find(|track| moves_mix(data, track.id)),
        }
    }

    /// The track whose mix the grids move: the first one that they do that to, because a
    /// key does not say which track it is played for.
    pub(in super::super) fn track(&self) -> Option<TrackId> {
        self.track.map(|track| track.id)
    }

    /// The modules that lead to something that is heard here, and those targets.
    pub(super) fn heard(&self, grid: &ModGridCandidate, run: Option<TrackId>) -> Vec<NodeId> {
        let targets = grid.nodes.iter().filter(|node| {
            matches!(&node.config, ModGridConfig::Target { target, .. }
                if self.has_target(target, run))
        });
        let mut heard: Vec<_> = targets.map(|node| node.id).collect();
        let mut at = 0;
        while let Some(&to) = heard.get(at) {
            for edge in grid.edges.iter().filter(|edge| edge.to.node == to) {
                let from = grid.nodes.iter().find(|node| node.id == edge.from.node);
                if let Some(from) = from
                    && !heard.contains(&from.id)
                    && self.has_source(&from.config)
                {
                    heard.push(from.id);
                }
            }
            at += 1;
        }
        heard
    }

    fn has_target(&self, target: &ModGridTarget, run: Option<TrackId>) -> bool {
        let target = match target {
            ModGridTarget::Absolute(target) => target,
            ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(_)) => {
                return run.is_some() && run == self.track();
            }
            // Nothing else of a track can move yet, and the one who plays it is told so.
            ModGridTarget::Relative(_) => return run.is_some_and(|track| self.plays_for(track)),
        };
        match &target.owner {
            TargetOwner::Track(id) => Some(*id) == self.track(),
            TargetOwner::Channel(id) => *id == self.instrument.channel.id,
            TargetOwner::Instance(id) => *id == self.instrument.id,
            TargetOwner::Patch(id) => *id == self.instrument.patch.id,
            TargetOwner::Bus(id) => *id == self.data.master.id,
            TargetOwner::Node(id) => {
                self.instrument.has_module(*id)
                    || (self.data.master.effects.nodes.iter()).any(|node| node.id == *id)
            }
        }
    }

    fn plays_for(&self, track: TrackId) -> bool {
        self.data.tracks.iter().any(|entry| {
            matches!(entry, Track::Instrument(entry)
                if entry.id == track && entry.instrument == Some(self.instrument.id))
        })
    }

    fn has_source(&self, config: &ModGridConfig) -> bool {
        let ModGridConfig::AudioTap { source } = config else {
            return true;
        };
        match source {
            // Tracks that share an instrument have one channel.
            ModGridAudioTap::TrackSourceChannel { track, .. } => self.plays_for(*track),
            ModGridAudioTap::Point(tap) => match tap.owner {
                AudioTapOwner::Channel(id) => id == self.instrument.channel.id,
                AudioTapOwner::Bus(id) => id == self.data.master.id,
            },
        }
    }
}

/// Whether a grid has a cable to the volume, pan or mute of a track.
fn moves_mix(data: &ProjectCandidate, track: TrackId) -> bool {
    data.mod_grids.iter().any(|grid| {
        let assigned = || invocations(grid).any(|run| run == Some(track));
        let wired = |node| grid.data().edges.iter().any(|edge| edge.to.node == node);
        (grid.data().nodes.iter()).any(|node| match &node.config {
            ModGridConfig::Target { target, .. } if wired(node.id) => match target {
                ModGridTarget::Relative(RelativeTarget::ThisTrackPerformanceMix(_)) => assigned(),
                ModGridTarget::Relative(_) => false,
                ModGridTarget::Absolute(target) => target.owner == TargetOwner::Track(track),
            },
            _ => false,
        })
    })
}
