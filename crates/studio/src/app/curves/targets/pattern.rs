//! What a pattern's lane can change. The clips of the pattern decide what that is: each
//! means the track that it lies on.
use super::*;
use perty_project::timeline::{
    BindingUnavailable, ClipTargetResolution, PatternPlacement, Placement, RelativeTarget,
    ResolvedClipTarget,
};

const NO_SLOTS: &str = "Studio cannot connect a pattern to modules yet. Automate them on the track";

fn clips(data: &ProjectCandidate, id: PatternId) -> impl Iterator<Item = &PatternPlacement> {
    data.placements
        .iter()
        .filter_map(move |placement| match placement {
            Placement::Pattern(clip) if clip.pattern == id => Some(clip),
            _ => None,
        })
}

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
    let instrument = instrument_tracks(data)
        .find(|entry| entry.id == track)
        .and_then(|track| track.instrument)
        .and_then(|id| data.instruments.iter().find(|entry| entry.id == id));
    let Some(instrument) = instrument else {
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
    if !data.patterns.iter().any(|pattern| pattern.id == id) {
        return Err("Pattern removed".into());
    }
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
        label: "Pitch".to_owned(),
        target: Target::Pattern(RelativeTarget::ThisTrackPitch),
        scale: Scale::Pitch,
        refusal: Some(Refusal::Pitch),
    });
    let mut instrument = mix(RelativeTarget::ThisSourceChannelMix)?;
    for (key, label, target) in [
        ("trim", "Trim", RelativeTarget::ThisSourceInstanceTrim),
        (
            "patch-trim",
            "Patch trim",
            RelativeTarget::ThisSourcePatchTrim,
        ),
    ] {
        instrument.push(choice(key, label, target, Scale::Percent)?);
    }
    let section = |key: &str, label: &str, choices, note| Section {
        key: key.to_owned(),
        label: label.to_owned(),
        choices,
        note,
    };
    Ok(vec![
        section("track", "Track", track, None),
        section("instrument", "Instrument", instrument, None),
        section("modules", "Modules", Vec::new(), Some(NO_SLOTS)),
    ])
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
        _ => None,
    };
    let data = snapshot.document().data();
    let length = (data.patterns.iter())
        .find(|pattern| pattern.id == id)
        .ok_or("Pattern removed")?
        .length
        .as_u64();
    let first = lane.points.first().map(|point| point.at.as_u64());
    let reach = Reach::new(snapshot)?;
    let mut refused: Option<(Refusal, PlacementId)> = None;
    let mut placed = false;
    for clip in clips(data, id) {
        placed = true;
        let refusal = match snapshot.document().resolve_clip_target(clip.id, lane.id)? {
            ClipTargetResolution::Resolved(resolved) => match absolute_of(resolved)? {
                Some(target) => {
                    let (read, refusal) = standing::absolute(snapshot, &reach, &target)?;
                    scale = scale.or(Some(read));
                    refusal
                }
                None => Some(Refusal::Pitch),
            },
            ClipTargetResolution::Unavailable(BindingUnavailable::NoInstrument) => {
                Some(Refusal::Silent)
            }
            ClipTargetResolution::Unavailable(_) => Some(Refusal::Unbound),
        };
        // The renderer leaves out a clip that ends before the first point. A repeated
        // clip is never longer than the pattern at a time.
        let span = clip.length_override.map_or(length, TickSpan::as_u64);
        let heard = span > 0 && first.is_some_and(|first| first <= span.min(length));
        // What surely stops the arrangement matters more than what may.
        let open = refused.is_none_or(|(known, _)| known == Refusal::Unknown);
        if let Some(refusal) = refusal.filter(|_| heard && open)
            && (refused.is_none() || refusal != Refusal::Unknown)
        {
            refused = Some((refusal, clip.id));
        }
    }
    Ok(Standing {
        scale: scale.unwrap_or(Scale::Percent),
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

/// A lane from elsewhere can change a module through one of the pattern's slots.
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
    let slot = pattern.node_slots.iter().find(|entry| entry.id == *slot)?;
    let parameter = match parameter {
        ParameterSelector::Native(key) => key.as_str().to_owned(),
        ParameterSelector::Script(id) => format!("Parameter {}", id.as_u16()),
    };
    Some(format!("{} → {parameter}", slot.name))
}
