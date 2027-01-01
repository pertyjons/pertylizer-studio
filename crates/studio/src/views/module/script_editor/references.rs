//! Module references in a script and their bindings.
use super::*;
use crate::views::module::{addressable, spec::script_parameters};
use perty_project::{
    mod_matrix::ModulationParameterLayer,
    script_bindings::{ScriptAudioChannel, ScriptParameterRepresentation},
    scripts::{ScriptDefinition, ScriptDomain},
};
use perty_render::owned_patch::script_signal_bindings;

/// A target the binding menus offer, under its module's heading.
#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    pub(super) group: String,
    pub(super) leaf: String,
    /// The node and the member that a reference to it spells, if one can.
    pub(super) member: Option<(NodeId, String)>,
    pub(super) target: ScriptBindingTarget,
}

/// The name match the editor proposes for a reference, only when the menus
/// offer the same output or readable physical parameter.
pub(super) fn offered(
    graph: &GraphDefinition,
    selector: &ScriptModuleSelector,
    offers: &[Offer],
) -> Option<ScriptBindingTarget> {
    let instance = usize::try_from(selector.instance().as_u32()).ok()?;
    let node = graph
        .nodes
        .iter()
        .filter(|n| script::module_name(&n.definition) == Some(selector.module().as_str()))
        .nth(instance.checked_sub(1)?)?;
    // Offers list outputs first, preserving their precedence over fields.
    offers
        .iter()
        .find(|offer| {
            (offer.member.as_ref())
                .is_some_and(|(id, member)| *id == node.id && member == selector.member().as_str())
        })
        .map(|offer| offer.target.clone())
}

/// The outputs that a Script of the domain `reader` can read, and the settings with readable
/// physical base values, grouped by module.
pub(super) fn offers(
    graph: &GraphDefinition,
    script: NodeId,
    reader: ScriptDomain,
    names: &PatchNames,
) -> Result<Vec<Offer>, Error> {
    let mixers = perty_project::voice_signals::control_mixers(graph);
    let mut offers = Vec::new();
    for node in graph.nodes.iter().filter(|n| n.id != script) {
        let group = names.module(node.id)?;
        let outputs: Vec<_> = if let NodeDefinition::Script(other) = &node.definition {
            script::outputs(other.domain()).to_vec()
        } else {
            let kind = super::super::ModuleType::of(&node.definition)?;
            (kind.outputs())
                .map(|port| (port.key, port.short_name))
                .collect()
        };
        for (key, name) in outputs {
            let port = PortKey::try_from(key.to_owned())?;
            for target in script_signal_bindings(&mixers, node, &port, reader) {
                let side = match &target {
                    ScriptBindingTarget::AudioSignal { channel, .. } => match channel {
                        ScriptAudioChannel::Left => " left",
                        ScriptAudioChannel::Right => " right",
                        ScriptAudioChannel::Mono => "",
                    },
                    _ => "",
                };
                offers.push(Offer {
                    group: group.to_owned(),
                    leaf: format!("{name}{side}"),
                    member: Some((node.id, key.to_owned())),
                    target,
                });
            }
        }
        match &node.definition {
            NodeDefinition::Script(other) => {
                offers.extend(parameters(node.id, other, group, true)?);
                continue;
            }
            NodeDefinition::ModMatrix(matrix) => {
                let rows = matrix
                    .slots()
                    .iter()
                    .filter_map(|slot| slot.script.as_ref());
                for other in rows.filter(|other| other.id() != script) {
                    let group = names.module(other.id())?;
                    offers.extend(parameters(other.id(), other.definition(), group, false)?);
                }
            }
            _ => {}
        }
        for field in addressable(&node.definition)? {
            let (heading, member) = (field.heading(group), field.key.clone());
            let key = ParameterKey::try_from(field.key)?;
            let Some(target) = perty_render::owned_patch::script_parameter_binding(node, key)
            else {
                continue;
            };
            offers.push(Offer {
                group: heading,
                leaf: field.label,
                member: Some((node.id, member)),
                target,
            });
        }
    }
    Ok(offers)
}

/// The parameters of another Script. A reference can spell those of a module.
fn parameters(
    node: NodeId,
    script: &ScriptDefinition,
    group: &str,
    spelled: bool,
) -> Result<Vec<Offer>, Error> {
    let history = script.parameter_state().history();
    let parameters = script_parameters(script)?.into_iter().map(|(id, label)| {
        let mut names = history.entries().iter();
        let name = names.find(|entry| entry.id == id).filter(|_| spelled);
        Offer {
            group: group.to_owned(),
            leaf: label,
            member: name.map(|entry| (node, entry.name.as_str().to_owned())),
            target: ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Script {
                    node,
                    parameter: id,
                },
                layer: ModulationParameterLayer::Base,
                representation: ScriptParameterRepresentation::Physical,
            },
        }
    });
    Ok(parameters.collect())
}

/// A target as a reader sees it: its module and its name there, as a closed
/// binding menu shows it, or its node and member.
pub(super) fn describe(
    target: &ScriptBindingTarget,
    offers: &[Offer],
    names: &PatchNames,
) -> String {
    if let Some(offer) = offers.iter().find(|o| &o.target == target) {
        return format!("{} › {}", offer.group, offer.leaf);
    }
    let node = |id: NodeId| {
        names
            .module(id)
            .map_or_else(|_| format!("Node {}", id.as_u64()), str::to_owned)
    };
    match target {
        ScriptBindingTarget::Signal { node: id, port }
        | ScriptBindingTarget::AudioSignal { node: id, port, .. } => {
            format!("{} · {}", node(*id), port.as_str())
        }
        ScriptBindingTarget::Parameter { address, .. } => match address {
            ScriptParameterAddress::Native {
                node: id,
                parameter,
            } => {
                format!("{} · {}", node(*id), parameter.as_str())
            }
            ScriptParameterAddress::Script {
                node: id,
                parameter,
            } => {
                format!("{} · parameter {}", node(*id), parameter.as_u16())
            }
        },
        ScriptBindingTarget::Constant(value) => format!("Constant {}", value.as_f32()),
    }
}

/// Whether the draft reads a reference.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Use {
    Read,
    /// Bound, but the compiled draft does not read it.
    Unread,
    /// The draft does not compile, so whether it reads the reference is unknown.
    Unknown,
}

#[derive(Clone, PartialEq)]
pub(super) struct Reference {
    pub(super) selector: ScriptModuleSelector,
    pub(super) target: Option<ScriptBindingTarget>,
    pub(super) used: Use,
}

/// The table's rows: the compiled draft's references, then bindings it does
/// not read. Until the draft compiles, the bindings it holds.
pub(super) fn references(check: &Check, bindings: &Bindings) -> Vec<Reference> {
    let row = |selector: &ScriptModuleSelector, used| Reference {
        selector: selector.clone(),
        target: bindings.get(selector).cloned(),
        used,
    };
    if !check.compiled {
        return bindings.keys().map(|s| row(s, Use::Unknown)).collect();
    }
    check
        .references
        .iter()
        .map(|s| row(s, Use::Read))
        .chain(
            bindings
                .keys()
                .filter(|s| !check.references.contains(s))
                .map(|s| row(s, Use::Unread)),
        )
        .collect()
}

/// The draft's state in one line per finding.
pub(super) fn summary(check: &Check, bindings: &Bindings) -> (String, ColorRole) {
    let placed =
        |p: &script::Problem| format!("Line {}, column {}: {}", p.line, p.column, p.message);
    if !check.compiled {
        let mut lines: Vec<String> = check.problems.iter().take(4).map(placed).collect();
        if lines.is_empty() {
            lines.push("The source does not compile.".to_owned());
        }
        if check.problems.len() > 4 {
            lines.push(format!("{} more", check.problems.len() - 4));
        }
        return (lines.join("\n"), ColorRole::Warning);
    }
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let unbound = check
        .references
        .iter()
        .filter(|s| !bindings.contains_key(*s))
        .count();
    let state = if check.plays {
        "Compiles"
    } else {
        "Compiles, but does not play"
    };
    let mut line = format!(
        "{state} · {} · {}",
        count(check.parameters.len(), "parameter", "parameters"),
        count(check.references.len(), "reference", "references"),
    );
    if unbound > 0 {
        line.push_str(&format!(" · {unbound} unbound"));
    }
    let mut lines = vec![line];
    lines.extend(check.problems.iter().take(4).map(placed));
    let role = if unbound > 0 || !check.problems.is_empty() {
        ColorRole::Warning
    } else {
        ColorRole::Muted
    };
    (lines.join("\n"), role)
}
