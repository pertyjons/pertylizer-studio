//! Resolves an instrument to its track, channel and stages.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(super) enum PerformanceStage {
    PatchTrim,
    Velocity,
    TrackMix,
    InstanceTrim,
    ChannelMix,
    ChannelLimiter,
    MasterFader,
    MasterLimiter,
    MasterMonitor,
    Output,
}

pub(super) fn performance_stages(policy: MixPolicy) -> &'static [PerformanceStage] {
    use PerformanceStage::{
        ChannelLimiter, ChannelMix, InstanceTrim, MasterFader, MasterLimiter, MasterMonitor,
        Output, PatchTrim, TrackMix, Velocity,
    };
    match policy {
        MixPolicy::FloatHeadroom => &[
            PatchTrim,
            Velocity,
            TrackMix,
            InstanceTrim,
            ChannelMix,
            MasterFader,
            MasterMonitor,
            Output,
        ],
        MixPolicy::V1Saturation => &[
            PatchTrim,
            Velocity,
            TrackMix,
            InstanceTrim,
            ChannelMix,
            ChannelLimiter,
            MasterFader,
            MasterLimiter,
            MasterMonitor,
            Output,
        ],
    }
}

pub(super) struct Binding<'a> {
    pub(super) instance: &'a InstrumentInstance,
    all: &'a [Track],
}

impl<'a> Binding<'a> {
    /// The tracks that play the instrument, in the order of the project.
    pub(super) fn tracks(&self) -> impl Iterator<Item = &'a InstrumentTrack> {
        let id = self.instance.id;
        self.all.iter().filter_map(move |track| match track {
            Track::Instrument(track) if track.instrument == Some(id) => Some(track),
            _ => None,
        })
    }

    pub(super) fn shares_instrument(&self) -> bool {
        self.tracks().nth(1).is_some()
    }
}

/// The lane of a track among the tracks that play the same instrument.
pub(super) fn track_lane(snapshot: &ProjectSnapshot, track: &InstrumentTrack) -> Result<NoteLane> {
    let before = snapshot
        .document()
        .data()
        .tracks
        .iter()
        .filter(|other| {
            matches!(other, Track::Instrument(other)
                if other.instrument == track.instrument && other.id < track.id)
        })
        .count();
    Ok(NoteLane::new(
        u16::try_from(before).map_err(|_| Fault::Overflow("instrument tracks"))?,
    ))
}

/// The same route selects and emits the signal path.
#[derive(Clone, Copy)]
pub(super) enum GraphRoute<'a> {
    Arrangement(&'a Binding<'a>),
    Audition(&'a InstrumentInstance),
}

impl<'a> From<&'a Binding<'a>> for GraphRoute<'a> {
    fn from(binding: &'a Binding<'a>) -> Self {
        Self::Arrangement(binding)
    }
}

impl<'a> GraphRoute<'a> {
    pub(super) fn instance(self) -> &'a InstrumentInstance {
        match self {
            Self::Arrangement(binding) => binding.instance,
            Self::Audition(instance) => instance,
        }
    }

    pub(super) fn stages(
        self,
        policy: MixPolicy,
    ) -> impl Iterator<Item = &'static PerformanceStage> {
        performance_stages(policy).iter().filter(move |stage| {
            !(matches!(self, Self::Audition(_)) && matches!(stage, PerformanceStage::TrackMix))
        })
    }

    pub(super) fn voices(self) -> VoiceCount {
        VoiceCount::measured(self.instance().performance.max_voices.as_u32())
    }
}

pub(super) fn source_placement<'a>(
    snapshot: &'a ProjectSnapshot,
    request: &PlacementSourceRequest,
) -> Result<&'a PatternPlacement> {
    snapshot
        .document()
        .data()
        .placements
        .iter()
        .find_map(|placement| match placement {
            Placement::Pattern(placed) if placed.id == request.placement() => Some(placed),
            _ => None,
        })
        .ok_or_else(|| unsupported(request.placement(), "pattern placement"))
}

pub(super) enum CompilerBindings<'a> {
    Single(Binding<'a>),
    Project,
}

pub(super) fn compiler_bindings<'a>(
    snapshot: &'a ProjectSnapshot,
    requests: &'a [PlacementSourceRequest],
    limits: &NativeLimits,
) -> Result<CompilerBindings<'a>> {
    let data = snapshot.document().data();
    if requests.len() > limits.passes.get() {
        return Err(Fault::Passes {
            required: SourcePassCount::new(requests.len()),
            limit: limits.passes,
        });
    }
    if requests.is_empty() {
        return Ok(CompilerBindings::Project);
    }
    let first = requests.first().ok_or(Fault::Project {
        namespace: data.allocation.namespace(),
        field: "empty note source request",
    })?;
    let mut instance = None;
    let mut multiple = false;
    for request in requests {
        if request.stop() != first.stop() {
            return Err(unsupported(
                request.placement(),
                "program stop disagreement",
            ));
        }
        let id = project_graph::checked_request(snapshot, request)?;
        if instance.is_some_and(|previous| previous != id) {
            multiple = true;
        }
        instance = Some(id);
    }
    let id = instance.ok_or(Fault::Project {
        namespace: data.allocation.namespace(),
        field: "missing instance",
    })?;
    if multiple || !data.returns.is_empty() || !data.mod_grids.is_empty() {
        return Ok(CompilerBindings::Project);
    }
    let binding = bind_instance(snapshot, id)?;
    Ok(if effects::listens_outside(binding.instance) {
        CompilerBindings::Project
    } else {
        CompilerBindings::Single(binding)
    })
}

pub(super) fn bind_instance(snapshot: &ProjectSnapshot, id: InstrumentId) -> Result<Binding<'_>> {
    let data = snapshot.document().data();
    let instance = data
        .instruments
        .iter()
        .find(|candidate| candidate.id == id)
        .ok_or_else(|| unsupported(id, "instance"))?;
    let binding = Binding {
        instance,
        all: &data.tracks,
    };
    if binding.tracks().next().is_none() {
        return Err(unsupported(id, "source track"));
    }
    Ok(binding)
}

pub(super) fn validate_settings(
    _snapshot: &ProjectSnapshot,
    instance: &InstrumentInstance,
    host: HostProfile,
) -> Result<()> {
    if host.capabilities().channel_layout() != ChannelLayout::Stereo {
        return Err(unsupported(instance.id, "stereo program layout"));
    }
    Ok(())
}

/// The authored volume of the master.
pub(super) fn master_gain(snapshot: &ProjectSnapshot) -> Result<Amplitude> {
    amplitude(snapshot.document().data().master.volume.as_gain().as_f32())
}
