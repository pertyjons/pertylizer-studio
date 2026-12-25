//! Sources and destinations offered by a route picker.
use super::*;

/// What a slot may read and modulate in one graph, and which of those the
/// owned-patch path plays. Under ADR-0104 Stage 8, active routes accept
/// executable control signals, all six macro sources, physical parameter
/// layers or a hosted Control Script, and target any executable modulatable
/// parameter on an active node.
pub(in crate::views::module) struct Choices {
    pub(super) sources: Vec<ChoiceOption>,
    pub(super) destinations: Vec<ChoiceOption>,
    /// The heading each offered value is listed under, a module's name or
    /// Macros, by token.
    pub(super) groups: BTreeMap<String, String>,
    pub(super) playable_sources: Vec<Value>,
    pub(super) playable_parameter_sources: Vec<ModulationParameter>,
    pub(super) playable_destinations: Vec<Value>,
}

impl Choices {
    pub fn new(scope: &Scope<'_>, matrix: NodeId) -> Result<Self, Error> {
        let none = || ChoiceOption {
            value: Value::Null,
            label: "None".into(),
            help: Some(NONE_HELP),
        };
        let mut choices = Self {
            sources: vec![none()],
            destinations: vec![none()],
            groups: BTreeMap::new(),
            playable_sources: Vec::new(),
            playable_parameter_sources: Vec::new(),
            playable_destinations: Vec::new(),
        };
        for source in MacroSource::ALL {
            let (label, help) = macro_text(source);
            let value = serde_json::to_value(ModulationSource::Macro(source))?;
            choices.group(&value, "Macros");
            choices.playable_sources.push(value.clone());
            choices.sources.push(ChoiceOption {
                value,
                label: label.into(),
                help: Some(help),
            });
        }
        let audible = audible(scope.graph);
        for node in scope.graph.nodes.iter().filter(|n| n.id != matrix) {
            let name = scope.names.module(node.id)?;
            if let NodeDefinition::Script(script) = &node.definition {
                if script.domain() == ScriptDomain::Control {
                    let value = serde_json::to_value(ModulationSource::Signal {
                        node: node.id,
                        port: PortKey::try_from("out".to_owned())?,
                    })?;
                    choices.group(&value, name);
                    choices.playable_sources.push(value.clone());
                    choices.sources.push(ChoiceOption {
                        value,
                        label: "Out".to_owned(),
                        help: Some("Control output computed by this Script."),
                    });
                }
                let owner = ParameterOwner::Script {
                    definition: script,
                    hosted: false,
                };
                // A Script that does not compile declares nothing to modulate.
                for descriptor in owner.descriptors().unwrap_or_default() {
                    let (Some(path), Some(label)) = (
                        descriptor["path"].as_str(),
                        descriptor["label"]
                            .as_str()
                            .filter(|l| !l.trim().is_empty())
                            .or_else(|| descriptor["name"].as_str()),
                    ) else {
                        continue;
                    };
                    let Some(id) = path.strip_prefix("/parameters/") else {
                        continue;
                    };
                    let parameter = ParameterSelector::Script(id.to_owned().try_into()?);
                    let target = ModulationParameter {
                        node: node.id,
                        parameter,
                    };
                    let value = serde_json::to_value(&target)?;
                    choices.playable_parameter_sources.push(target);
                    if audible.contains(&node.id) {
                        choices.playable_destinations.push(value.clone());
                    }
                    choices.group(&value, name);
                    choices.destinations.push(ChoiceOption {
                        value,
                        label: label.to_owned(),
                        help: None,
                    });
                }
                continue;
            }
            let kind = super::super::ModuleType::of(&node.definition)?;
            for port in kind.outputs() {
                let value = serde_json::to_value(ModulationSource::Signal {
                    node: node.id,
                    port: PortKey::try_from(port.key.to_owned())?,
                })?;
                if supports_modulation_outlet(&node.definition, port.key) {
                    choices.playable_sources.push(value.clone());
                }
                choices.group(&value, name);
                choices.sources.push(ChoiceOption {
                    value,
                    label: port.short_name.to_owned(),
                    help: Some(port.description),
                });
            }
            let variant = kind.variant();
            let mut targets: Vec<(String, String, Option<&'static str>)> = Vec::new();
            // Pitch is a control of oscillators and samplers rather than a stored field.
            if variant == "oscillator" {
                targets.push((
                    "pitch".into(),
                    "Pitch".into(),
                    Some("Pitch of the oscillator."),
                ));
            } else if variant == "sampler" {
                targets.push((
                    "pitch".into(),
                    "Pitch".into(),
                    Some("Pitch of the sampler."),
                ));
            }
            targets.extend(
                kind.continuous()?
                    .into_iter()
                    .map(|field| (field.key.to_owned(), field.label, field.help)),
            );
            for (key, label, help) in targets {
                let target = ModulationParameter {
                    node: node.id,
                    parameter: ParameterSelector::Native(ParameterKey::try_from(key.clone())?),
                };
                let value = serde_json::to_value(&target)?;
                if supports_parameter_target(&node.definition, &key) {
                    choices.playable_parameter_sources.push(target);
                    if audible.contains(&node.id) {
                        choices.playable_destinations.push(value.clone());
                    }
                }
                choices.group(&value, name);
                choices
                    .destinations
                    .push(ChoiceOption { value, label, help });
            }
        }
        Ok(choices)
    }

    fn source_playable(&self, source: &Value) -> bool {
        if self.playable_sources.contains(source) {
            return true;
        }
        matches!(
            serde_json::from_value::<ModulationSource>(source.clone()),
            Ok(ModulationSource::Parameter { address, .. })
                if self.playable_parameter_sources.contains(&address)
        )
    }

    fn group(&mut self, value: &Value, group: &str) {
        self.groups.insert(value.to_string(), group.to_owned());
    }

    /// Turns a matrix's source and destination fields into choices over its
    /// graph. A value the graph does not offer, such as a parameter source,
    /// stays as one more choice.
    pub fn apply(&self, fields: &mut [Field], scope: &Scope<'_>) {
        for field in fields {
            let (offered, source) = match slot_field(field.key()) {
                Some((_, "source")) => (&self.sources, true),
                Some((_, "destination")) => (&self.destinations, false),
                _ => continue,
            };
            let mut options = offered.clone();
            // A value the graph does not offer is kept as its own choice.
            if !options.iter().any(|o| o.value == field.value) {
                options.push(ChoiceOption {
                    label: describe(&field.value, source, scope),
                    value: field.value.clone(),
                    help: Some("Kept from the project. Not offered for a new route."),
                });
            }
            field.kind = Kind::Choice {
                options,
                exact: None,
                groups: self.groups.clone(),
            };
        }
    }

    /// How a route stands, from its fields' native tokens.
    pub(super) fn status(&self, route: &Route) -> Status {
        let warning = |text, detail| Status {
            text,
            detail,
            role: ColorRole::Warning,
        };
        let muted = |text, detail| Status {
            text,
            detail,
            role: ColorRole::Muted,
        };
        const BOTH: &str = "A route needs both a source and a destination.";
        // A token the field cannot read is reported, never taken for an empty end.
        let (Ok(source), Ok(destination)) = (
            serde_json::from_str::<Value>(&route.source),
            serde_json::from_str::<Value>(&route.destination),
        ) else {
            return warning(
                "Unreadable route",
                "A field of this route holds a value Studio cannot read.",
            );
        };
        if route.hosted {
            return if destination.is_null() {
                warning(
                    "Choose a destination",
                    "A hosted Script route needs a destination.",
                )
            } else if !route.enabled {
                muted("Off", "The route is kept but does not apply.")
            } else if !self.playable_destinations.contains(&destination) {
                warning(
                    "Destination not played",
                    "The owned-patch path plays a route only into a supported modulatable \
                     parameter on an active node.",
                )
            } else {
                muted(
                    "Script route",
                    "A hosted Control Script computes this route at unity scale on the \
                     owned-patch path. Studio itself has no audio output.",
                )
            };
        }
        match (source.is_null(), destination.is_null()) {
            (true, true) => return muted("", ""),
            (true, false) => return warning("Choose a source", BOTH),
            (false, true) => return warning("Choose a destination", BOTH),
            (false, false) => {}
        }
        if !route.enabled {
            muted("Off", "The route is kept but does not apply.")
        } else if !self.source_playable(&source) {
            warning(
                "Source not played",
                "The owned-patch path plays routes from executable control signal outputs, \
                 all six macros, supported physical parameter layers or a hosted Control Script.",
            )
        } else if !self.playable_destinations.contains(&destination) {
            warning(
                "Destination not played",
                "The owned-patch path plays a route only into a supported modulatable \
                 parameter on an active node (filter, oscillator, amplifier, LFO, envelope, \
                 sampler or Script).",
            )
        } else if route.amount.abs().to_bits() == 0 {
            muted(
                "Zero amount",
                "The route has no effect until its amount differs from zero.",
            )
        } else {
            muted(
                "Playable",
                "The owned-patch path plays this route. Studio itself has no audio output.",
            )
        }
    }
}

fn supports_modulation_outlet(def: &NodeDefinition, port: &str) -> bool {
    if !is_control_modulation_source(def) {
        return false;
    }
    match (def, port) {
        (NodeDefinition::KineticModulator(_), "out" | "vel" | "acc")
        | (NodeDefinition::Euclidean(_), "gate" | "accent")
        | (NodeDefinition::RandomGates(_), "gate" | "cv")
        | (NodeDefinition::TuringMachine(_), "pitch" | "gate")
        | (NodeDefinition::PitchTracker(_), "pitch_cv" | "gate")
        | (NodeDefinition::BeatDetector(_), "out" | "gate")
        | (NodeDefinition::ChaoticOsc(_), "out" | "out_y") => true,
        (
            NodeDefinition::Euclidean(_)
            | NodeDefinition::TuringMachine(_)
            | NodeDefinition::RandomGates(_)
            | NodeDefinition::PitchTracker(_),
            _,
        ) => false,
        (_, "out") => true,
        _ => false,
    }
}

fn supports_parameter_target(def: &NodeDefinition, key: &str) -> bool {
    matches!(
        (def, key),
        (NodeDefinition::Filter(_), "cutoff" | "resonance")
            | (
                NodeDefinition::Oscillator(_),
                "pitch" | "detune" | "frequency" | "level"
            )
            | (NodeDefinition::Amplifier(_), "level" | "pan")
            | (NodeDefinition::Lfo(_), "rate" | "depth")
            | (
                NodeDefinition::Envelope(_),
                "attack" | "decay" | "sustain" | "release" | "velocity_sensitivity"
            )
            | (
                NodeDefinition::Sampler(_),
                "pitch" | "level" | "velocity_sensitivity"
            )
    )
}

fn macro_text(source: MacroSource) -> (&'static str, &'static str) {
    match source {
        MacroSource::Velocity => ("Velocity", "Velocity of the note that started the voice."),
        MacroSource::NoteNumber => ("Note number", "Pitch of the note that started the voice."),
        MacroSource::Aftertouch => ("Aftertouch", "Channel pressure."),
        MacroSource::ModWheel => ("Mod wheel", "Modulation wheel position."),
        MacroSource::PitchBend => ("Pitch bend", "Pitch bend wheel position."),
        MacroSource::PolyAftertouch => ("Poly aftertouch", "Pressure on the voice's own key."),
    }
}

/// A source or destination the graph does not offer, as a reader sees it.
fn describe(value: &Value, source: bool, scope: &Scope<'_>) -> String {
    let node = |id: NodeId| {
        scope
            .names
            .module(id)
            .map_or_else(|_| format!("Node {}", id.as_u64()), str::to_owned)
    };
    let parameter = |address: &ModulationParameter| {
        let member = match &address.parameter {
            ParameterSelector::Native(key) => key.as_str().to_owned(),
            ParameterSelector::Script(id) => format!("parameter {}", id.as_u16()),
        };
        format!("{} · {member}", node(address.node))
    };
    if source {
        match serde_json::from_value::<ModulationSource>(value.clone()) {
            Ok(ModulationSource::Macro(m)) => macro_text(m).0.to_owned(),
            Ok(ModulationSource::Signal { node: id, port }) => {
                format!("{} · {}", node(id), port.as_str())
            }
            Ok(ModulationSource::Parameter { address, layer }) => {
                format!("{} ({layer:?} value)", parameter(&address))
            }
            Err(_) => value.to_string(),
        }
    } else {
        serde_json::from_value::<ModulationParameter>(value.clone())
            .map_or_else(|_| value.to_string(), |address| parameter(&address))
    }
}
