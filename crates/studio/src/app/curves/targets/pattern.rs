//! What a pattern's lane can change. The clips of the pattern decide what that is: each
//! means the track that it lies on.
use super::{
    super::bindings::{clips, instrument},
    standing::Standing,
    *,
};
use perty_project::{
    identity::NodeBindingSlotId,
    notes::ClipTick,
    patterns::ClipLength,
    timeline::{
        BindingUnavailable, ClipTargetResolution, NodeBinding, RelativeTarget, ResolvedClipTarget,
    },
};
use std::collections::BTreeSet;

mod modules;

const UNPLACED: &str = "Place the pattern on a track to automate the modules of its instrument";

fn mix_key(parameter: MixParameter) -> Option<&'static str> {
    MIX.iter()
        .find(|(known, ..)| *known == parameter)
        .map(|(_, key, ..)| *key)
}

fn native(owner: TargetOwner, key: &str) -> Result<AbsoluteTarget, Error> {
    Ok(AbsoluteTarget {
        owner,
        parameter: ParameterKey::try_from(key.to_owned())?.into(),
    })
}

/// What `target` means for a clip on `track`, or nothing without an instrument.
fn aim(
    data: &ProjectCandidate,
    track: TrackId,
    target: &RelativeTarget,
) -> Result<Option<AbsoluteTarget>, Error> {
    let Some(instrument) = instrument(data, track) else {
        return Ok(None);
    };
    let mixed = |owner, parameter| mix_key(parameter).map(|key| native(owner, key)).transpose();
    match target {
        RelativeTarget::ThisTrackPerformanceMix(parameter) => {
            mixed(TargetOwner::Track(track), *parameter)
        }
        RelativeTarget::ThisSourceChannelMix(parameter) => {
            mixed(TargetOwner::Channel(instrument.channel.id), *parameter)
        }
        RelativeTarget::ThisSourceInstanceTrim => {
            native(TargetOwner::Instance(instrument.id), "trim").map(Some)
        }
        RelativeTarget::ThisSourcePatchTrim => {
            native(TargetOwner::Patch(instrument.patch.id), "trim").map(Some)
        }
        _ => Ok(None),
    }
}

/// A track's mix and an instrument's, which every track with an instrument has.
pub(super) fn sections(snapshot: &ProjectSnapshot, id: PatternId) -> Result<Vec<Section>, Error> {
    let data = snapshot.document().data();
    let pattern = (data.patterns.iter())
        .find(|pattern| pattern.id == id)
        .ok_or("Pattern removed")?;
    let reach = Reach::new(snapshot)?;
    let choice = |key: &str, label: &str, target: RelativeTarget, scale| -> Result<_, Error> {
        let mut refusal = None;
        for clip in clips(data, id) {
            refusal = match aim(data, clip.track, &target)? {
                Some(target) => reach.ask(&target),
                None => Some(Refusal::Silent),
            };
            if refusal.is_some() {
                break;
            }
        }
        Ok(Choice {
            key: key.to_owned(),
            group: None,
            label: label.to_owned(),
            target: Target::Pattern(target),
            scale,
            refusal,
        })
    };
    let mix = |target: fn(MixParameter) -> RelativeTarget| {
        MIX.into_iter()
            .map(|(parameter, key, label, scale)| choice(key, label, target(parameter), scale))
            .collect::<Result<Vec<_>, _>>()
    };
    let mut track = mix(RelativeTarget::ThisTrackPerformanceMix)?;
    track.push(Choice {
        key: "pitch".to_owned(),
        group: None,
        label: "Pitch".to_owned(),
        target: Target::Pattern(RelativeTarget::ThisTrackPitch),
        scale: Scale::Pitch,
        refusal: Some(Refusal::Pitch),
    });
    let mut whole = mix(RelativeTarget::ThisSourceChannelMix)?;
    for (key, label, target) in [
        ("trim", "Trim", RelativeTarget::ThisSourceInstanceTrim),
        (
            "patch-trim",
            "Patch trim",
            RelativeTarget::ThisSourcePatchTrim,
        ),
    ] {
        whole.push(choice(key, label, target, Scale::Trim)?);
    }
    let section = |key: &str, label: &str, choices, note| Section {
        key: key.to_owned(),
        label: label.to_owned(),
        choices,
        note,
    };
    let mut sections = vec![
        section("track", "Track", track, None),
        section("instrument", "Instrument", whole, None),
    ];
    let modules = modules::sections(snapshot, &reach, pattern)?;
    if modules.is_empty() {
        sections.push(section("modules", "Modules", Vec::new(), Some(UNPLACED)));
    }
    sections.extend(modules);
    Ok(sections)
}

/// Whether a clip gets as far as the lane's first point. The renderer leaves out the
/// others. A repeated clip is never longer than its source at a time.
pub(in crate::app::curves) fn hears(
    placed: Option<TickSpan>,
    length: ClipLength,
    first: Option<ClipTick>,
) -> bool {
    let length = length.as_u64();
    let span = placed.map_or(length, TickSpan::as_u64);
    span > 0 && first.is_some_and(|first| first.as_u64() <= span.min(length))
}

/// The module that a placement connects to the target's slot. Placements on one track
/// with the same module give a lane the same meaning, so one answer serves them all.
pub(in crate::app::curves) fn module(
    target: &RelativeTarget,
    bindings: &[NodeBinding],
) -> Option<NodeId> {
    let RelativeTarget::Node { slot, .. } = target else {
        return None;
    };
    (bindings.iter())
        .find(|binding| binding.slot == *slot)
        .and_then(|binding| binding.node)
}

/// What a lane changes when it is heard in a placement.
pub(in crate::app::curves) fn meant(
    snapshot: &ProjectSnapshot,
    placement: PlacementId,
    lane: AutomationLaneId,
) -> Result<Option<AbsoluteTarget>, Error> {
    let data = snapshot.document().data();
    let meant = match snapshot.document().resolve_clip_target(placement, lane)? {
        ClipTargetResolution::Resolved(resolved) => absolute_of(resolved)?,
        ClipTargetResolution::Unavailable(_) => None,
    };
    meant
        .map(|target| standing::plain(data, target))
        .transpose()
}

/// What the lane changes, under every clip that plays it.
pub(super) fn reached(
    snapshot: &ProjectSnapshot,
    id: PatternId,
    lane: &Lane,
    target: &RelativeTarget,
) -> Result<Vec<AbsoluteTarget>, Error> {
    let data = snapshot.document().data();
    let pattern = (data.patterns.iter()).find(|pattern| pattern.id == id);
    let length = pattern.ok_or("Pattern removed")?.length;
    let first = lane
        .points
        .first()
        .map(|point| ClipTick::new(point.at.as_u64()));
    let mut asked = BTreeSet::new();
    let mut targets = Vec::new();
    for clip in clips(data, id) {
        if !hears(clip.length_override, length, first)
            || !asked.insert((clip.track, module(target, &clip.node_bindings)))
        {
            continue;
        }
        if let Some(target) = meant(snapshot, clip.id, lane.id)?
            && !targets.contains(&target)
        {
            targets.push(target);
        }
    }
    Ok(targets)
}

/// How a pattern's lane stands with every clip. The first one that refuses it stops the
/// whole arrangement.
pub(super) fn standing(
    snapshot: &ProjectSnapshot,
    id: PatternId,
    lane: &Lane,
    target: &RelativeTarget,
) -> Result<Standing, Error> {
    let mut scale = match target {
        RelativeTarget::ThisTrackPerformanceMix(parameter)
        | RelativeTarget::ThisSourceChannelMix(parameter) => MIX
            .iter()
            .find(|(known, ..)| known == parameter)
            .map(|(.., scale)| *scale),
        RelativeTarget::ThisTrackPitch => Some(Scale::Pitch),
        RelativeTarget::ThisSourceInstanceTrim | RelativeTarget::ThisSourcePatchTrim => {
            Some(Scale::Trim)
        }
        _ => None,
    };
    let data = snapshot.document().data();
    let unresolved = match target {
        RelativeTarget::Node { slot, parameter } => known(data, id, *slot, parameter),
        _ => None,
    };
    let length = (data.patterns.iter())
        .find(|pattern| pattern.id == id)
        .ok_or("Pattern removed")?
        .length;
    let first = (lane.points.first()).map(|point| ClipTick::new(point.at.as_u64()));
    let mut asked = BTreeSet::new();
    let reach = Reach::new(snapshot)?;
    let mut refused: Option<(Refusal, PlacementId)> = None;
    let mut placed = false;
    for clip in clips(data, id) {
        placed = true;
        let heard = hears(clip.length_override, length, first);
        if !asked.insert((clip.track, module(target, &clip.node_bindings), heard)) {
            continue;
        }
        let refusal = match snapshot.document().resolve_clip_target(clip.id, lane.id)? {
            ClipTargetResolution::Resolved(resolved) => match absolute_of(resolved)? {
                Some(target) => {
                    let (read, refusal) = standing::absolute(snapshot, &reach, &target)?;
                    scale = Some(if scale.is_some_and(|previous| previous != read) {
                        Scale::Percent
                    } else {
                        read
                    });
                    refusal
                }
                None => Some(Refusal::Pitch),
            },
            ClipTargetResolution::Unavailable(BindingUnavailable::NoInstrument) => {
                Some(Refusal::Silent)
            }
            ClipTargetResolution::Unavailable(_) => Some(Refusal::Unbound),
        };
        // What surely stops the lane matters more than what may.
        let open = refused.is_none_or(|(known, _)| known == Refusal::Unknown);
        if let Some(refusal) = refusal.filter(|_| heard && open)
            && (refused.is_none() || refusal != Refusal::Unknown)
        {
            refused = Some((refusal, clip.id));
        }
    }
    Ok(Standing {
        scale: scale.unwrap_or_else(|| unresolved.as_ref().map_or(Scale::Percent, Scale::of)),
        refusal: if placed {
            refused.map(|(refusal, _)| refusal)
        } else {
            Some(Refusal::Unplaced)
        },
        clip: refused.map(|(_, clip)| clip),
    })
}

/// The resolved target by its owner. A track's pitch has no such name.
fn absolute_of(resolved: ResolvedClipTarget) -> Result<Option<AbsoluteTarget>, Error> {
    let mixed = |owner, parameter| mix_key(parameter).map(|key| native(owner, key)).transpose();
    match resolved {
        ResolvedClipTarget::TrackMix { track, parameter } => {
            mixed(TargetOwner::Track(track), parameter)
        }
        ResolvedClipTarget::ChannelMix { channel, parameter } => {
            mixed(TargetOwner::Channel(channel), parameter)
        }
        ResolvedClipTarget::InstanceTrim(id) => native(TargetOwner::Instance(id), "trim").map(Some),
        ResolvedClipTarget::PatchTrim(id) => native(TargetOwner::Patch(id), "trim").map(Some),
        ResolvedClipTarget::Node { node, parameter } => Ok(Some(AbsoluteTarget {
            owner: TargetOwner::Node(node),
            parameter,
        })),
        ResolvedClipTarget::BoundTarget { owner, parameter } => {
            Ok(Some(AbsoluteTarget { owner, parameter }))
        }
        ResolvedClipTarget::TrackPitch(_) => Ok(None),
    }
}

/// What a slot's parameter is. Any clip that binds the slot knows. While none does, the
/// modules that the pattern could mean must agree about it.
fn known(
    data: &ProjectCandidate,
    id: PatternId,
    slot: NodeBindingSlotId,
    parameter: &ParameterSelector,
) -> Option<Addressable> {
    let read = |node: &GraphNode| {
        let known = addressable(&node.definition).ok()?;
        known.into_iter().find(|known| known.selector == *parameter)
    };
    let bound = clips(data, id).filter_map(|clip| {
        let bindings = &clip.node_bindings;
        let bound = bindings.iter().find(|binding| binding.slot == slot)?;
        standing::node(data, bound.node?)
    });
    bound.into_iter().find_map(read).or_else(|| {
        let mut all = clips(data, id)
            .filter_map(|clip| instrument(data, clip.track))
            .flat_map(|entry| {
                entry
                    .patch
                    .graph
                    .nodes
                    .iter()
                    .chain(entry.channel.inserts.nodes())
            })
            .filter_map(read);
        let first = all.next()?;
        all.all(|other| (other.name(), other.shape) == (first.name(), first.shape))
            .then_some(first)
    })
}

/// The name of a lane that changes a module through one of the pattern's slots.
pub(super) fn slot_name(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    target: &Target,
) -> Option<String> {
    let (Owner::Pattern(id), Target::Pattern(RelativeTarget::Node { slot, parameter })) =
        (owner, target)
    else {
        return None;
    };
    let data = snapshot.document().data();
    let pattern = data.patterns.iter().find(|pattern| pattern.id == id)?;
    let entry = pattern.node_slots.iter().find(|entry| entry.id == *slot)?;
    let label = known(data, id, *slot, parameter).map(|known| known.name());
    let label = label.unwrap_or_else(|| match parameter {
        ParameterSelector::Native(key) => key.as_str().to_owned(),
        ParameterSelector::Script(id) => format!("Parameter {}", id.as_u16()),
    });
    Some(format!("{} → {label}", entry.name))
}
