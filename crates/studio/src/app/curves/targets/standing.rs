//! How a lane reads, and whether the arrangement plays it. The lane can be one that
//! Studio does not offer, such as for an instrument that its track no longer plays.
use super::*;
use perty_project::graph::NodeDefinition;

/// What is known of a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::curves) struct Standing {
    pub scale: Scale,
    pub refusal: Option<Refusal>,
    /// The clip whose track has the refusal, for a pattern.
    pub clip: Option<PlacementId>,
}

impl Standing {
    /// The status line, which is empty while nothing is wrong.
    pub fn warning(self) -> String {
        let Some(refusal) = self.refusal else {
            return String::new();
        };
        let text = refusal.text();
        let place = self
            .clip
            .map_or_else(String::new, |id| format!(" · Placement {}", id.as_u64()));
        match refusal {
            Refusal::Unknown | Refusal::Unplaced => format!("{text}{place}"),
            _ => format!("The arrangement plays without this lane. {text}{place}"),
        }
    }
}

pub(in crate::app::curves) fn standing(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    lane: &Lane,
) -> Result<Standing, Error> {
    let (scale, refusal) = match (&lane.target, owner) {
        (Target::Track(TrackLaneTarget::Absolute(target)), _) => {
            absolute(snapshot, &Reach::new(snapshot)?, target)?
        }
        (Target::Pattern(target), Owner::Pattern(id)) => {
            return pattern::standing(snapshot, id, lane, target);
        }
        _ => (Scale::Percent, Some(Refusal::Fixed)),
    };
    Ok(Standing {
        scale,
        refusal,
        clip: None,
    })
}

/// The parameters that a lane changes in the arrangement. A lane without points, or of
/// a pattern that is not placed, changes none.
pub(in crate::app::curves) fn reached(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    lane: &Lane,
) -> Result<Vec<AbsoluteTarget>, Error> {
    if lane.points.is_empty() {
        return Ok(Vec::new());
    }
    match (&lane.target, owner) {
        (Target::Track(TrackLaneTarget::Absolute(target)), _) => {
            Ok(vec![plain(snapshot.document().data(), target.clone())?])
        }
        (Target::Pattern(target), Owner::Pattern(id)) => {
            pattern::reached(snapshot, id, lane, target)
        }
        _ => Ok(Vec::new()),
    }
}

pub(super) fn node(data: &ProjectCandidate, id: NodeId) -> Option<&GraphNode> {
    let instruments = data
        .instruments
        .iter()
        .flat_map(|entry| (entry.patch.graph.nodes.iter()).chain(&entry.channel.inserts.nodes));
    let effects = (data.returns.iter())
        .flat_map(|bus| &bus.effects.nodes)
        .chain(&data.master.effects.nodes);
    instruments.chain(effects).find(|node| node.id == id)
}

/// A module's parameter by the name that Studio shows. The renderer knows the tone of a
/// delay by an older name as well.
pub(in crate::app::curves) fn current(
    definition: &NodeDefinition,
    parameter: &ParameterSelector,
) -> Result<ParameterSelector, Error> {
    Ok(match (definition, parameter) {
        (NodeDefinition::Delay(_), ParameterSelector::Native(key)) if key.as_str() == "tone" => {
            ParameterKey::try_from("high_cut_position".to_owned())?.into()
        }
        (NodeDefinition::Oscillator(_), ParameterSelector::Native(key))
            if key.as_str() == "uni_detune" =>
        {
            ParameterKey::try_from("unison_detune".to_owned())?.into()
        }
        _ => parameter.clone(),
    })
}

/// Whether a lane can move the field at this path.
pub(in crate::app::curves) fn plays(definition: &NodeDefinition, path: &str) -> bool {
    is_live_candidate(definition, path) || is_driven(definition, path.trim_start_matches('/'))
}

/// Whether a module has the parameter and can change it during playback. A module that
/// is not connected can still have it.
pub(in crate::app::curves) fn supports(
    definition: &NodeDefinition,
    parameter: &ParameterSelector,
) -> Result<bool, Error> {
    let parameter = current(definition, parameter)?;
    Ok(addressable(definition)?
        .iter()
        .any(|known| known.selector == parameter && plays(definition, &known.path)))
}

/// The target by the name that Studio shows. A trim has an older name too.
pub(in crate::app::curves) fn plain(
    data: &ProjectCandidate,
    mut target: AbsoluteTarget,
) -> Result<AbsoluteTarget, Error> {
    match (&target.owner, &target.parameter) {
        (TargetOwner::Instance(_) | TargetOwner::Patch(_), ParameterSelector::Native(key))
            if key.as_str() == "volume" =>
        {
            target.parameter = ParameterKey::try_from("trim".to_owned())?.into();
        }
        (TargetOwner::Node(id), parameter) => {
            if let Some(node) = node(data, *id) {
                target.parameter = current(&node.definition, parameter)?;
            }
        }
        _ => {}
    }
    Ok(target)
}

pub(super) fn absolute(
    snapshot: &ProjectSnapshot,
    reach: &Reach<'_>,
    target: &AbsoluteTarget,
) -> Result<(Scale, Option<Refusal>), Error> {
    let data = snapshot.document().data();
    let absolute = &plain(data, target.clone())?;
    let listed = Target::Track(TrackLaneTarget::Absolute(absolute.clone()));
    let TargetOwner::Node(id) = absolute.owner else {
        return Ok((mix_scale(&absolute.parameter), reach.ask(absolute)));
    };
    let Some(node) = node(data, id) else {
        return Ok((Scale::Percent, Some(Refusal::Silent)));
    };
    let choices = reach.module(node)?;
    if let Some(choice) = choices.iter().find(|choice| choice.target == listed) {
        return Ok((choice.scale, choice.refusal));
    }
    let known = (addressable(&node.definition)?.into_iter())
        .find(|parameter| parameter.selector == absolute.parameter);
    let scale = match &known {
        Some(parameter) if parameter.switch => Scale::Switch,
        _ => Scale::Percent,
    };
    let silent = choices
        .iter()
        .any(|choice| choice.refusal == Some(Refusal::Silent));
    Ok((
        scale,
        Some(match known {
            _ if silent => Refusal::Silent,
            Some(_) => Refusal::Fixed,
            None => Refusal::Unknown,
        }),
    ))
}
