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

pub(super) struct StageCounts {
    pub(super) nodes: usize,
    pub(super) edges: usize,
    pub(super) derived: usize,
}

/// The same route determines the storage quotes and the emitted signal path.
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

    /// Storage of the stages: nodes, edges and nodes with an identity. Each track of a
    /// shared instrument has a gate and a mix stage, and one sum joins them.
    pub(super) fn stage_counts(self, policy: MixPolicy) -> StageCounts {
        let stages = self.stages(policy).count();
        match self {
            Self::Arrangement(binding) if binding.shares_instrument() => {
                let lanes = binding.tracks().count();
                StageCounts {
                    nodes: stages + 2 * lanes,
                    edges: stages + 3 * lanes - 1,
                    derived: stages + lanes - 1,
                }
            }
            _ => StageCounts {
                nodes: stages,
                edges: stages,
                derived: stages,
            },
        }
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
    Project(project_graph::ProjectBindings<'a>),
}

pub(super) fn binding<'a>(
    snapshot: &'a ProjectSnapshot,
    requests: &'a [PlacementSourceRequest],
    limits: &NativeLimits,
) -> Result<Binding<'a>> {
    match compiler_bindings(snapshot, requests, limits)? {
        CompilerBindings::Single(binding) => Ok(binding),
        CompilerBindings::Project(_) => Err(Fault::Project {
            namespace: snapshot.document().data().allocation.namespace(),
            field: "single-instrument component quote for a whole project",
        }),
    }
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
        return Ok(CompilerBindings::Project(
            project_graph::ProjectBindings::prepare(snapshot, requests, limits)?,
        ));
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
        let placed = source_placement(snapshot, request)?;
        let track = data
            .tracks
            .iter()
            .find_map(|track| match track {
                Track::Instrument(track) if track.id == placed.track => Some(track),
                _ => None,
            })
            .ok_or_else(|| unsupported(placed.id, "instrument track binding"))?;
        let id = track
            .instrument
            .ok_or_else(|| unsupported(track.id, "unbound instrument"))?;
        if instance.is_some_and(|previous| previous != id) {
            multiple = true;
        }
        instance = Some(id);
        if placed.transpose.as_semitones().as_f32().abs() > 127.0 {
            return Err(unsupported(
                placed.id,
                "transpose outside supported keyboard-offset domain",
            ));
        }
        let _pattern = data
            .patterns
            .iter()
            .find(|pattern| pattern.id == placed.pattern)
            .ok_or_else(|| unsupported(placed.id, "pattern"))?;
    }
    let id = instance.ok_or(Fault::Project {
        namespace: data.allocation.namespace(),
        field: "missing instance",
    })?;
    if multiple || !data.returns.is_empty() || mod_grids::has_general_mod_grids(snapshot) {
        Ok(CompilerBindings::Project(
            project_graph::ProjectBindings::prepare(snapshot, requests, limits)?,
        ))
    } else {
        Ok(CompilerBindings::Single(bind_instance(snapshot, id)?))
    }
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

/// Constant-fold only the closed static Macro-to-master shape for whole-project compilation
/// (leaving general Mod Grids for runtime emission).
pub(super) fn master_gain(snapshot: &ProjectSnapshot) -> Result<(Amplitude, Option<Disposition>)> {
    master_gain_for_route(snapshot, true)
}

/// Constant-fold only the closed static Macro-to-master shape. When `allow_runtime_mod_grids`
/// is true (whole-project compilation), general Mod Grids are left for runtime emission; when
/// false (single-instrument audition), non-foldable Mod Grids are explicitly refused rather than
/// silently omitted.
pub(super) fn master_gain_for_route(
    snapshot: &ProjectSnapshot,
    allow_runtime_mod_grids: bool,
) -> Result<(Amplitude, Option<Disposition>)> {
    use perty_project::{
        automation::TargetOwner,
        mod_grid::{ModCombine, ModGridConfig, ModGridScope, ModGridTarget},
        parameter_reference::ParameterSelector,
    };
    let data = snapshot.document().data();
    let base = data.master.volume.as_gain().as_f32();
    if data.mod_grids.is_empty()
        || (allow_runtime_mod_grids && mod_grids::has_general_mod_grids(snapshot))
    {
        return Ok((amplitude(base)?, None));
    }
    // This route folds one closed static shape and leaves out every other one.
    let general = || Fault::ModGrid {
        graph: data.mod_grids[0].data().id,
        node: None,
        refusal: ModGridRefusal::ArrangementOnly,
    };
    // V1 bounds its stored fader before composing the grid offset. Qualify
    // only bases already inside that domain; retain other native gain intent.
    if !(0.0..=2.0).contains(&base) {
        return Err(Fault::ModGrid {
            graph: data.mod_grids[0].data().id,
            node: None,
            refusal: ModGridRefusal::MasterVolume,
        });
    }
    let [grid] = data.mod_grids.as_slice() else {
        return Err(general());
    };
    let grid = grid.data();
    if grid.scope != ModGridScope::Global
        || !grid.assigned_tracks.is_empty()
        || grid.nodes.len() != 2
    {
        return Err(general());
    }
    let macro_node = grid.nodes.iter().find_map(|node| match &node.config {
        ModGridConfig::Macro { value, .. } => Some((node.id, *value)),
        _ => None,
    });
    let target_node = grid.nodes.iter().find_map(|node| match &node.config {
        ModGridConfig::Target {
            target: ModGridTarget::Absolute(target),
            amount,
            combine: ModCombine::Add,
        } if target.owner == TargetOwner::Bus(data.master.id)
            && matches!(&target.parameter, ParameterSelector::Native(key) if key.as_str() == "volume") =>
        {
            Some((node.id, *amount))
        }
        _ => None,
    });
    let (Some((source, value)), Some((target, amount))) = (macro_node, target_node) else {
        return Err(general());
    };
    let [edge] = grid.edges.as_slice() else {
        return Err(general());
    };
    if edge.from.node != source
        || edge.from.port.as_str() != "out"
        || edge.to.node != target
        || edge.to.port.as_str() != "in"
    {
        return Err(general());
    }
    let refuse = || Fault::ModGrid {
        graph: grid.id,
        node: Some(target),
        refusal: ModGridRefusal::TinyValue,
    };
    let value = value.as_normalized().as_f32();
    let amount = amount.as_f32();
    if base.is_subnormal() || value.is_subnormal() || amount.is_subnormal() {
        return Err(refuse());
    }
    // Admission must not depend on the caller's flush-to-zero flags. Widen
    // only the cold underflow check; the admitted coefficient uses f32 steps.
    let tiny = |value: f64| value != 0.0 && value.abs() < f64::from(f32::MIN_POSITIVE);
    if tiny(f64::from(value) * f64::from(amount)) {
        return Err(refuse());
    }
    // Finite unit value, finite depth and bounded base cannot overflow here.
    let contribution = value * amount;
    // V1 starts each block at positive zero and skips zero contributions.
    let mut offset = 0.0_f32;
    if contribution != 0.0 {
        offset += contribution;
    }
    if tiny(f64::from(base) + f64::from(offset)) {
        return Err(refuse());
    }
    let effective = base + offset;
    Ok((
        amplitude(effective.clamp(0.0, 2.0))?,
        Some(Disposition::StaticMasterModGrid {
            graph: grid.id,
            target,
        }),
    ))
}
