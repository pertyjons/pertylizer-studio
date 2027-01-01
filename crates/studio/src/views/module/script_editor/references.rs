//! Module references in a script and their bindings.
use super::*;
use crate::views::module::addressable;

/// A target the binding menus offer, under its module's heading.
#[derive(Clone, PartialEq)]
pub(super) struct Offer {
    pub(super) group: String,
    pub(super) leaf: String,
    pub(super) target: ScriptBindingTarget,
}

/// The name match the editor proposes for a reference, only when the menus
/// offer the same output or readable physical parameter.
pub(super) fn offered(
    graph: &GraphDefinition,
    script: NodeId,
    selector: &ScriptModuleSelector,
    offers: &[Offer],
) -> Option<ScriptBindingTarget> {
    let instance = usize::try_from(selector.instance().as_u32()).ok()?;
    let node = graph
        .nodes
        .iter()
        .filter(|n| n.id != script)
        .filter(|n| script::module_name(&n.definition) == Some(selector.module().as_str()))
        .nth(instance.checked_sub(1)?)?;
    // Offers list outputs first, preserving their precedence over fields.
    offers
        .iter()
        .find(|offer| offer.member() == Some((node.id, selector.member().as_str())))
        .map(|offer| offer.target.clone())
}

impl Offer {
    pub(super) fn member(&self) -> Option<(NodeId, &str)> {
        match &self.target {
            ScriptBindingTarget::Signal { node, port } => Some((*node, port.as_str())),
            ScriptBindingTarget::Parameter {
                address: ScriptParameterAddress::Native { node, parameter },
                ..
            } => Some((*node, parameter.as_str())),
            _ => None,
        }
    }
}

/// Outputs and settings with readable physical base values, grouped by module.
/// Other Scripts have no lexical module name and are omitted.
pub(super) fn offers(
    graph: &GraphDefinition,
    script: NodeId,
    names: &PatchNames,
) -> Result<Vec<Offer>, Error> {
    let mut offers = Vec::new();
    for node in graph.nodes.iter().filter(|n| n.id != script) {
        if matches!(node.definition, NodeDefinition::Script(_)) {
            continue;
        }
        let group = names.module(node.id)?.to_owned();
        let kind = super::super::ModuleType::of(&node.definition)?;
        for port in kind.outputs() {
            offers.push(Offer {
                group: group.clone(),
                leaf: port.short_name.to_owned(),
                target: ScriptBindingTarget::Signal {
                    node: node.id,
                    port: PortKey::try_from(port.key.to_owned())?,
                },
            });
        }
        for field in addressable(&node.definition)? {
            let (heading, key) = (field.heading(&group), ParameterKey::try_from(field.key)?);
            let Some(target) = perty_render::owned_patch::script_parameter_binding(node, key)
            else {
                continue;
            };
            offers.push(Offer {
                group: heading,
                leaf: field.label,
                target,
            });
        }
    }
    Ok(offers)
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
