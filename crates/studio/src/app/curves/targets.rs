//! What a lane can change, by the names that the rest of Studio shows.
mod pattern;
mod standing;
use super::*;
use crate::views::{
    module::{Addressable, Shape, addressable, in_group},
    patch::PatchNames,
};
use lane::NewSlot;
pub(super) use pattern::{hears, meant, module};
use perty_project::{
    automation::{AbsoluteTarget, TargetOwner, TrackLaneTarget},
    document::{InstrumentInstance, InstrumentTrack, Track},
    graph::{GraphNode, NodeDefinition},
    identity::{GraphId, NodeId},
    mod_grid::{ModGridCandidate, ModGridDefinition, ModGridScope, ModGridTarget, ModGridVersion},
    parameter_reference::ParameterSelector,
    sampling::UnitValue,
    timeline::MixParameter,
    values::ParameterKey,
};
use perty_render::owned_patch::{
    ModGridReach, ModGridRefusal,
    jobs::{live_parameters::is_live_candidate, mod_grid_reach},
};
pub(super) use standing::{plain, reached, standing, supports};

use perty_render::owned_patch::AutomationScale;

/// Display and numeric entry share the renderer's travel. Points stay normalized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Scale {
    Native {
        map: AutomationScale,
        factor: f64,
        unit: &'static str,
    },
    Script(f64, f64, &'static str),
    Trim,
    Percent,
    Pan,
    Mute,
    Switch,
    /// Four octaves to each side.
    Pitch,
}

impl Scale {
    pub fn text(self, value: f32) -> String {
        match self {
            Self::Native { .. } | Self::Script(..) | Self::Trim => self.number(value),
            Self::Percent => format!("{:.0}%", value * 100.),
            Self::Pan => match ((value * 2. - 1.) * 100.).round() {
                0. => "Center".to_owned(),
                side if side < 0. => format!("{:.0}% L", -side),
                side => format!("{side:.0}% R"),
            },
            Self::Pitch => format!("{:+.1} st", value * 96. - 48.),
            Self::Mute if value >= 0.5 => "Muted".to_owned(),
            Self::Mute => "Heard".to_owned(),
            Self::Switch if value >= 0.5 => "On".to_owned(),
            Self::Switch => "Off".to_owned(),
        }
    }

    /// The numbers that a value is typed as, with their unit. A switch has names.
    pub fn range(self) -> Option<(f64, f64, &'static str)> {
        match self {
            Self::Native { map, factor, unit } => Some((
                f64::from(map.native(UnitValue::MIN)) / factor,
                f64::from(map.native(UnitValue::MAX)) / factor,
                unit,
            )),
            Self::Script(lo, hi, unit) => Some((lo, hi, unit)),
            Self::Trim => Some((0., 200., "%")),
            Self::Percent => Some((0., 100., "%")),
            Self::Pan => Some((-100., 100., "")),
            Self::Pitch => Some((-48., 48., "st")),
            Self::Mute | Self::Switch => None,
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Self::Native { .. } | Self::Script(..) => "Value in the module's units",
            Self::Trim => "Gain as a percentage of unity",
            Self::Percent => "Value of the point, as a share of the parameter's range",
            Self::Pan => "Value of the point. −100 is left and 100 is right",
            Self::Pitch => "Value of the point, in semitones",
            Self::Mute | Self::Switch => "Value from this point on",
        }
    }

    fn module(node: &GraphNode, parameter: &Addressable) -> Self {
        if let ParameterSelector::Native(key) = &parameter.selector
            && let Some((map, domain)) =
                AutomationScale::for_parameter(&node.definition, key.as_str())
        {
            let (factor, unit) = crate::views::module::automation_units(domain);
            return Self::Native { map, factor, unit };
        }
        Self::of(parameter)
    }

    pub fn display(self, level: f32, (low, high): (f64, f64)) -> f64 {
        if let Self::Native { map, factor, .. } = self
            && let Ok(value) = UnitValue::try_from(level)
        {
            return f64::from(map.native(value)) / factor;
        }
        low + f64::from(level) * (high - low)
    }

    pub fn normalized(self, value: f64, range: (f64, f64)) -> Result<f32, Error> {
        if let Self::Native { map, factor, .. } = self {
            if value == range.0 {
                return Ok(0.);
            }
            if value == range.1 {
                return Ok(1.);
            }
            return map
                .normalized(value * factor)
                .map(|v| v.as_normalized().as_f32())
                .ok_or_else(|| "Outside the parameter range".into());
        }
        Ok(through(value, range))
    }

    pub fn uses_module_units(self) -> bool {
        matches!(self, Self::Native { .. } | Self::Script(..))
    }

    pub fn decimal(self, value: f64) -> String {
        let precision = if self.uses_module_units() { 4 } else { 1 };
        decimal(value, precision)
    }

    pub(super) fn tracker_value(self, level: f32) -> String {
        match self.range() {
            Some((low, high, _)) => decimal(self.display(level, (low, high)), 2),
            None => self.text(level),
        }
    }

    pub(super) fn tracker_heading(self, name: String) -> String {
        let unit = match self {
            Self::Pan => "%",
            _ => self.range().map_or("", |(_, _, unit)| unit.trim()),
        };
        if unit.is_empty() {
            name
        } else {
            format!("{name} ({unit})")
        }
    }

    pub fn number(self, level: f32) -> String {
        let Some((low, high, unit)) = self.range() else {
            return self.text(level);
        };
        let mut text = self.decimal(self.display(level, (low, high)));
        if unit == "%" || self.uses_module_units() {
            text.push_str(unit);
        }
        text
    }

    /// How a module's parameter reads.
    fn of(parameter: &Addressable) -> Self {
        if let Some((lo, hi, unit)) = parameter.script_range {
            Self::Script(lo, hi, unit)
        } else if parameter.shape == Shape::Switch {
            Self::Switch
        } else {
            Self::Percent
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

/// How far a value is through its range, in the precision that points hold.
pub(super) fn through(value: f64, (low, high): (f64, f64)) -> f32 {
    ((value - low) / (high - low)) as f32
}

fn decimal(value: f64, precision: usize) -> String {
    let text = format!("{value:.precision$}");
    digits(text.trim_end_matches('0').trim_end_matches('.').to_owned())
}

/// The digits of a number, without the sign of a zero.
pub(super) fn digits(text: String) -> String {
    let zero = (text.trim_start_matches('-').trim_matches(['0', '.'])).is_empty();
    if zero { "0".to_owned() } else { text }
}

/// What a track, a channel and a return bus can change in their mix.
const MIX: [(MixParameter, &str, &str, Scale); 3] = [
    (MixParameter::Volume, "volume", "Volume", Scale::Percent),
    (MixParameter::Pan, "pan", "Pan", Scale::Pan),
    (MixParameter::Mute, "mute", "Mute", Scale::Mute),
];

fn mix_scale(parameter: &ParameterSelector) -> Scale {
    let ParameterSelector::Native(key) = parameter else {
        return Scale::Percent;
    };
    (MIX.iter().find(|(_, name, ..)| *name == key.as_str()))
        .map_or(Scale::Percent, |(.., scale)| *scale)
}

/// One parameter that a lane can change.
pub(super) struct Choice {
    pub key: String,
    /// The entry of a list that it belongs to, such as a segment.
    pub group: Option<String>,
    pub label: String,
    pub target: Target,
    pub scale: Scale,
    pub refusal: Option<Refusal>,
}

impl Choice {
    /// The name that tells it from all others in its section.
    pub fn name(&self) -> String {
        in_group(self.group.as_deref(), &self.label)
    }
}

/// Why the arrangement cannot play a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    /// Nothing in the arrangement plays the target.
    Silent,
    /// The parameter cannot change while the song plays.
    Fixed,
    /// Studio has no such parameter. The renderer can still know it by an older name.
    Unknown,
    /// The renderer has no automation of a track's pitch.
    Pitch,
    /// A clip leaves the lane's module open, or its track has no such thing.
    Unbound,
    /// No clip plays the pattern.
    Unplaced,
}

impl Refusal {
    pub fn text(self) -> &'static str {
        match self {
            Self::Silent => "It does not play in the arrangement",
            Self::Fixed => "This parameter cannot change while the song plays",
            Self::Unknown => {
                "Studio does not know this parameter. The arrangement may play without it"
            }
            Self::Pitch => "The arrangement cannot play pitch automation yet",
            Self::Unbound => "A clip of this pattern has no module for it. Its Inspector sets one",
            Self::Unplaced => "No clip plays this pattern, so the lane is not heard",
        }
    }
}

/// Parameters that belong together, such as those of one module.
pub(super) struct Section {
    pub key: String,
    pub label: String,
    pub choices: Vec<Choice>,
    /// Why there is nothing to choose.
    pub note: Option<&'static str>,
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
    fn new(snapshot: &'a ProjectSnapshot) -> Result<Self, Error> {
        Ok(Self {
            reach: mod_grid_reach(snapshot)?,
            asker: ModGridCandidate {
                version: ModGridVersion,
                id: GraphId::try_from(1)?,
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
            group: None,
            label: label.to_owned(),
            refusal: self.ask(&target),
            target: Target::Track(TrackLaneTarget::Absolute(target)),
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
            .map(|(_, key, label, scale)| self.native(owner, key, label, scale))
            .collect()
    }

    /// A module's parameters that can change while it plays.
    fn module(&self, node: &GraphNode) -> Result<Vec<Choice>, Error> {
        let owner = TargetOwner::Node(node.id);
        let mut choices: Vec<_> = addressable(&node.definition)?
            .into_iter()
            .filter(|parameter| is_live_candidate(&node.definition, &parameter.path))
            .map(|parameter| {
                let scale = Scale::module(node, &parameter);
                let Addressable {
                    key,
                    group,
                    label,
                    selector,
                    ..
                } = parameter;
                Choice {
                    group,
                    ..self.choice(&owner, selector, &key, &label, scale)
                }
            })
            .collect();
        // A module that does not play silences all its parameters, including those
        // that a Mod Grid cannot answer for. The rows of a Mod Matrix play one by one.
        if !matches!(node.definition, NodeDefinition::ModMatrix(_))
            && choices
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

/// Everything that a lane is offered. A track has its mix and its instrument.
pub(super) fn sections(snapshot: &ProjectSnapshot, owner: Owner) -> Result<Vec<Section>, Error> {
    let data = snapshot.document().data();
    let id = match owner {
        Owner::Project => return project_sections(snapshot),
        Owner::Track(id) => id,
        Owner::Pattern(id) => return pattern::sections(snapshot, id),
    };
    let track = instrument_tracks(data)
        .find(|track| track.id == id)
        .ok_or("Track removed")?;
    let Some(instrument) = track
        .instrument
        .and_then(|id| data.instruments.iter().find(|entry| entry.id == id))
    else {
        return Ok(Vec::new());
    };
    let reach = Reach::new(snapshot)?;
    let mut sections = vec![Section {
        key: "track".to_owned(),
        label: "Track".to_owned(),
        choices: reach.mix(&TargetOwner::Track(id))?,
        note: None,
    }];
    sections.extend(instrument_sections(&reach, instrument)?);
    Ok(sections)
}

fn project_sections(snapshot: &ProjectSnapshot) -> Result<Vec<Section>, Error> {
    let data = snapshot.document().data();
    let reach = Reach::new(snapshot)?;
    let mut sections = vec![Section {
        key: "master".into(),
        label: "Master".into(),
        note: None,
        choices: vec![reach.native(
            &TargetOwner::Bus(data.master.id),
            "volume",
            "Volume",
            Scale::Trim,
        )?],
    }];
    for bus in &data.returns {
        sections.push(Section {
            key: format!("return-{}", bus.id.as_u64()),
            label: format!("Return · {}", bus.metadata.name),
            note: None,
            choices: reach.mix(&TargetOwner::Bus(bus.id))?,
        });
    }
    Ok(sections)
}

fn instrument_sections(
    reach: &Reach<'_>,
    instrument: &InstrumentInstance,
) -> Result<Vec<Section>, Error> {
    let channel = &instrument.channel;
    let mut whole = reach.mix(&TargetOwner::Channel(channel.id))?;
    for (key, label, owner) in [
        ("trim", "Trim", TargetOwner::Instance(instrument.id)),
        (
            "patch-trim",
            "Patch trim",
            TargetOwner::Patch(instrument.patch.id),
        ),
    ] {
        let mut choice = reach.native(&owner, "trim", label, Scale::Trim)?;
        choice.key = key.to_owned();
        whole.push(choice);
    }
    let mut sections = vec![Section {
        key: "instrument".to_owned(),
        label: "Instrument".to_owned(),
        choices: whole,
        note: None,
    }];
    sections.extend(
        module_sections(reach, instrument)?
            .into_iter()
            .map(|(_, s)| s),
    );
    Ok(sections)
}

/// The insert effects in the order that they play, which also numbers their names.
pub(super) fn inserts(instrument: &InstrumentInstance) -> Vec<&GraphNode> {
    let channel = &instrument.channel;
    (channel.insert_order.iter())
        .filter_map(|id| channel.inserts.nodes.iter().find(|node| node.id == *id))
        .collect()
}

/// The modules and effects of an instrument that have something to change.
fn module_sections(
    reach: &Reach<'_>,
    instrument: &InstrumentInstance,
) -> Result<Vec<(NodeId, Section)>, Error> {
    let graph = &instrument.patch.graph;
    let mut sections = Vec::new();
    let inserts = inserts(instrument);
    let names = PatchNames::for_patch(graph, inserts.iter().copied())?;
    for node in graph.nodes.iter().chain(inserts) {
        let choices = reach.module(node)?;
        if !choices.is_empty() {
            let section = Section {
                key: format!("node-{}", node.id.as_u64()),
                label: names.module(node.id)?.to_owned(),
                choices,
                note: None,
            };
            sections.push((node.id, section));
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
    target: &Target,
) -> Option<(&'a Section, &'a Choice)> {
    sections.iter().find_map(|section| {
        let choice = (section.choices.iter()).find(|choice| choice.target == *target)?;
        Some((section, choice))
    })
}

/// How the lane's values read.
pub(super) fn scale(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    sections: &[Section],
    lane: &Lane,
) -> Result<Scale, Error> {
    if matches!(
        lane.target,
        Target::Pattern(perty_project::timeline::RelativeTarget::Node { .. })
    ) {
        return Ok(standing(snapshot, owner, lane)?.scale);
    }
    match find(sections, &lane.target) {
        Some((_, choice)) => Ok(choice.scale),
        None => Ok(standing(snapshot, owner, lane)?.scale),
    }
}

/// The lane's parameter, with the module or mix that has it.
pub(super) fn name(
    snapshot: &ProjectSnapshot,
    owner: Owner,
    sections: &[Section],
    target: &Target,
) -> String {
    // A slot can mean another module in every clip, so it has a name of its own.
    if let Some(name) = pattern::slot_name(snapshot, owner, target) {
        return name;
    }
    find(sections, target).map_or_else(
        || "Unlisted parameter".to_owned(),
        |(section, choice)| format!("{} → {}", section.label, choice.name()),
    )
}

#[cfg(test)]
mod tests;
