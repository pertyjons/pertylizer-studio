//! What a lane can change, by the names that the rest of Studio shows.
use super::*;
use crate::views::{
    module::{Addressable, addressable},
    patch::PatchNames,
};
use perty_project::{
    automation::{AbsoluteTarget, TargetOwner, TrackLaneTarget},
    document::{InstrumentInstance, InstrumentTrack, Track},
    graph::GraphNode,
    identity::GraphId,
    mod_grid::{ModGridCandidate, ModGridDefinition, ModGridScope, ModGridTarget, ModGridVersion},
    parameter_reference::ParameterSelector,
    sampling::UnitValue,
    values::ParameterKey,
};
use perty_render::owned_patch::{
    ModGridReach, ModGridRefusal,
    jobs::{live_parameters::is_live_candidate, mod_grid_reach},
};

/// How a lane's values read. A module's own units stay with the renderer, so its
/// parameters show how far they are through their range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scale {
    Percent,
    Pan,
    Mute,
    Switch,
}

impl Scale {
    pub fn text(self, value: f32) -> String {
        match self {
            Self::Percent => format!("{:.0}%", value * 100.),
            Self::Pan => match ((value * 2. - 1.) * 100.).round() {
                0. => "Center".to_owned(),
                side if side < 0. => format!("{:.0}% L", -side),
                side => format!("{side:.0}% R"),
            },
            Self::Mute if value >= 0.5 => "Muted".to_owned(),
            Self::Mute => "Heard".to_owned(),
            Self::Switch if value >= 0.5 => "On".to_owned(),
            Self::Switch => "Off".to_owned(),
        }
    }

    pub fn stepped(self) -> bool {
        matches!(self, Self::Mute | Self::Switch)
    }

    /// The nearest value that a point can have.
    pub fn value(self, raw: f32) -> Result<UnitValue, Error> {
        let raw = raw.clamp(0., 1.);
        Ok(UnitValue::try_from(if self.stepped() {
            raw.round()
        } else {
            raw
        })?)
    }
}

/// What a track, a channel and a return bus can change in their mix.
const MIX: [(&str, &str, Scale); 3] = [
    ("volume", "Volume", Scale::Percent),
    ("pan", "Pan", Scale::Pan),
    ("mute", "Mute", Scale::Mute),
];

fn mix_scale(parameter: &ParameterSelector) -> Scale {
    let ParameterSelector::Native(key) = parameter else {
        return Scale::Percent;
    };
    (MIX.iter().find(|(name, ..)| *name == key.as_str()))
        .map_or(Scale::Percent, |(_, _, scale)| *scale)
}

/// One parameter that a lane can change.
pub(super) struct Choice {
    pub key: String,
    pub label: String,
    pub target: TrackLaneTarget,
    pub scale: Scale,
    pub refusal: Option<Refusal>,
}

/// Why the arrangement cannot play a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// Other tracks play the same instrument, which has one mix stage.
    Shared,
    /// Nothing in the arrangement plays the target.
    Silent,
    /// The parameter cannot change while the song plays.
    Fixed,
    /// Studio has no such parameter. The renderer can still know it by an older name.
    Unknown,
}

impl Refusal {
    /// The status line of a lane that is refused.
    pub fn warning(self) -> String {
        match self {
            Self::Unknown => self.text().to_owned(),
            _ => format!(
                "The arrangement cannot play with this lane. {}",
                self.text()
            ),
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Shared => "Other tracks share this instrument. Automate the instrument instead",
            Self::Silent => "It does not play in the arrangement",
            Self::Fixed => "This parameter cannot change while the song plays",
            Self::Unknown => "Studio does not know this parameter. The arrangement may refuse it",
        }
    }
}

/// Parameters that belong together, such as those of one module.
pub(super) struct Section {
    pub key: String,
    pub label: String,
    pub choices: Vec<Choice>,
}

/// The renderer's answers about targets. Automation and Mod Grids reach the same
/// compiled mixes and modules, but a Mod Grid can change fewer module parameters, so
/// its other refusals say nothing about a lane.
struct Reach<'a> {
    reach: ModGridReach<'a>,
    /// An absolute target needs a grid to ask from, and none of its content.
    asker: ModGridDefinition,
}

impl<'a> Reach<'a> {
    fn new(snapshot: &'a ProjectSnapshot, graph: GraphId) -> Result<Self, Error> {
        Ok(Self {
            reach: mod_grid_reach(snapshot)?,
            asker: ModGridCandidate {
                version: ModGridVersion,
                id: graph,
                name: String::new(),
                description: String::new(),
                color: None,
                scope: ModGridScope::Global,
                assigned_tracks: Vec::new(),
                nodes: Vec::new(),
                edges: Vec::new(),
            }
            .try_into()?,
        })
    }

    fn ask(&self, target: &AbsoluteTarget) -> Option<Refusal> {
        let owner = &target.owner;
        let target = ModGridTarget::Absolute(target.clone());
        match self.reach.target(&self.asker, &target)? {
            ModGridRefusal::SharedInstrument { .. } => Some(Refusal::Shared),
            ModGridRefusal::Destination | ModGridRefusal::NotInstrumentTrack => {
                Some(Refusal::Silent)
            }
            // A Mod Grid can change fewer module parameters than a lane can.
            ModGridRefusal::Parameter(_) if !matches!(owner, TargetOwner::Node(_)) => {
                Some(Refusal::Fixed)
            }
            _ => None,
        }
    }

    fn choice(
        &self,
        owner: &TargetOwner,
        parameter: ParameterSelector,
        key: &str,
        label: &str,
        scale: Scale,
    ) -> Choice {
        let target = AbsoluteTarget {
            owner: owner.clone(),
            parameter,
        };
        Choice {
            key: key.to_owned(),
            label: label.to_owned(),
            refusal: self.ask(&target),
            target: TrackLaneTarget::Absolute(target),
            scale,
        }
    }

    fn native(
        &self,
        owner: &TargetOwner,
        key: &str,
        label: &str,
        scale: Scale,
    ) -> Result<Choice, Error> {
        let parameter = ParameterKey::try_from(key.to_owned())?.into();
        Ok(self.choice(owner, parameter, key, label, scale))
    }

    fn mix(&self, owner: &TargetOwner) -> Result<Vec<Choice>, Error> {
        MIX.into_iter()
            .map(|(key, label, scale)| self.native(owner, key, label, scale))
            .collect()
    }

    /// A module's parameters that can change while it plays.
    fn module(&self, node: &GraphNode) -> Result<Vec<Choice>, Error> {
        let owner = TargetOwner::Node(node.id);
        let mut choices: Vec<_> = addressable(&node.definition)?
            .into_iter()
            .filter(|parameter| is_live_candidate(&node.definition, &parameter.path))
            .map(|parameter| {
                let Addressable {
                    key,
                    label,
                    selector,
                    switch,
                    ..
                } = parameter;
                let scale = if switch {
                    Scale::Switch
                } else {
                    Scale::Percent
                };
                self.choice(&owner, selector, &key, &label, scale)
            })
            .collect();
        // A module that does not play silences all its parameters, including those
        // that a Mod Grid cannot answer for.
        if choices
            .iter()
            .any(|choice| choice.refusal == Some(Refusal::Silent))
        {
            for choice in &mut choices {
                choice.refusal = Some(Refusal::Silent);
            }
        }
        Ok(choices)
    }
}

/// Everything that a lane of `track` is offered: its mix, and its instrument.
pub(super) fn sections(snapshot: &ProjectSnapshot, owner: Owner) -> Result<Vec<Section>, Error> {
    let data = snapshot.document().data();
    let Owner::Track(id) = owner;
    let track = instrument_tracks(data)
        .find(|track| track.id == id)
        .ok_or("Track removed")?;
    let Some(instrument) = track
        .instrument
        .and_then(|id| data.instruments.iter().find(|entry| entry.id == id))
    else {
        return Ok(Vec::new());
    };
    let reach = Reach::new(snapshot, instrument.patch.graph.id)?;
    let mut sections = vec![Section {
        key: "track".to_owned(),
        label: "Track".to_owned(),
        choices: reach.mix(&TargetOwner::Track(id))?,
    }];
    sections.extend(instrument_sections(&reach, instrument)?);
    Ok(sections)
}

fn instrument_sections(
    reach: &Reach<'_>,
    instrument: &InstrumentInstance,
) -> Result<Vec<Section>, Error> {
    let (graph, channel) = (&instrument.patch.graph, &instrument.channel);
    let mut whole = reach.mix(&TargetOwner::Channel(channel.id))?;
    for (key, label, owner) in [
        ("trim", "Trim", TargetOwner::Instance(instrument.id)),
        (
            "patch-trim",
            "Patch trim",
            TargetOwner::Patch(instrument.patch.id),
        ),
    ] {
        let mut choice = reach.native(&owner, "trim", label, Scale::Percent)?;
        choice.key = key.to_owned();
        whole.push(choice);
    }
    let mut sections = vec![Section {
        key: "instrument".to_owned(),
        label: "Instrument".to_owned(),
        choices: whole,
    }];
    let inserts: Vec<_> = (channel.insert_order.iter())
        .filter_map(|id| channel.inserts.nodes.iter().find(|node| node.id == *id))
        .collect();
    let names = PatchNames::for_patch(graph, inserts.iter().copied())?;
    for node in graph.nodes.iter().chain(inserts) {
        let choices = reach.module(node)?;
        if !choices.is_empty() {
            sections.push(Section {
                key: format!("node-{}", node.id.as_u64()),
                label: names.module(node.id)?.to_owned(),
                choices,
            });
        }
    }
    Ok(sections)
}

fn instrument_tracks(data: &ProjectCandidate) -> impl Iterator<Item = &InstrumentTrack> {
    data.tracks.iter().filter_map(|track| match track {
        Track::Instrument(track) => Some(track),
        Track::Automation(_) => None,
    })
}

/// What the lane changes, with the section it is found in. A project made elsewhere can
/// have lanes that Studio does not offer.
pub(super) fn find<'a>(
    sections: &'a [Section],
    target: &TrackLaneTarget,
) -> Option<(&'a Section, &'a Choice)> {
    sections.iter().find_map(|section| {
        let choice = (section.choices.iter()).find(|choice| choice.target == *target)?;
        Some((section, choice))
    })
}

/// How a lane for `target` reads, and why the arrangement cannot play it. The target
/// can be one that Studio does not offer, such as a module of an instrument that the
/// track no longer plays.
pub(super) fn standing(
    snapshot: &ProjectSnapshot,
    sections: &[Section],
    target: &TrackLaneTarget,
) -> Result<(Scale, Option<Refusal>), Error> {
    if let Some((_, choice)) = find(sections, target) {
        return Ok((choice.scale, choice.refusal));
    }
    let TrackLaneTarget::Absolute(absolute) = target else {
        return Ok((Scale::Percent, Some(Refusal::Fixed)));
    };
    let data = snapshot.document().data();
    let Some(any) = data.instruments.first() else {
        return Ok((Scale::Percent, Some(Refusal::Silent)));
    };
    let reach = Reach::new(snapshot, any.patch.graph.id)?;
    let TargetOwner::Node(id) = absolute.owner else {
        return Ok((mix_scale(&absolute.parameter), reach.ask(absolute)));
    };
    let instruments = data
        .instruments
        .iter()
        .flat_map(|entry| (entry.patch.graph.nodes.iter()).chain(&entry.channel.inserts.nodes));
    let effects = (data.returns.iter())
        .flat_map(|bus| &bus.effects.nodes)
        .chain(&data.master.effects.nodes);
    let Some(node) = instruments.chain(effects).find(|node| node.id == id) else {
        return Ok((Scale::Percent, Some(Refusal::Silent)));
    };
    let choices = reach.module(node)?;
    if let Some(choice) = choices.iter().find(|choice| choice.target == *target) {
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

pub(super) fn name(sections: &[Section], target: &TrackLaneTarget) -> String {
    find(sections, target).map_or_else(
        || "Unlisted parameter".to_owned(),
        |(section, choice)| format!("{} → {}", section.label, choice.label),
    )
}

#[cfg(test)]
mod tests;
