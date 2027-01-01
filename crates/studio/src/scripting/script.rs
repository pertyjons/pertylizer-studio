//! Script source checks, lexical module references and draft application.
//!
//! A reference such as `flt-1.cutoff` names a module lexically. Only the
//! Script's binding table says which node it reads: a name match is offered as
//! a proposal and never written without the user choosing it.
use crate::document::Error;
use perty_project::{
    authoring::{
        operations::{GraphTarget, NodeTarget, ProjectOperation},
        parameter_fields::ParameterOwner,
        presentation,
    },
    document::InstrumentInstance,
    graph::{GraphDefinition, NodeDefinition},
    identity::NodeId,
    script_bindings::{
        ScriptBinding, ScriptBindingTable, ScriptBindingTarget, ScriptModuleInstance,
        ScriptModuleSelector,
    },
    scripts::{ScriptDefinition, ScriptDomain},
    values::ParameterKey,
};
use perty_script::{
    completion::Dialect,
    playback::{OutputSlots, refused_outputs},
};
use std::collections::{BTreeMap, BTreeSet};

/// The source of a new control Script.
pub(crate) const STARTER: &str = "\
# A control Script. Read a module as name-number.member, such as lfo-1.out,
# and bind each such reference in the Script editor.
param depth = 0.5 [0, 1] \"Depth\"
out1 = depth
";

/// The source of a new Script in a Mod Matrix row.
pub(crate) const ROW_STARTER: &str = "\
# Computes the signal of this route, which its amount scales.
out = sin(phasor(1) * tau)
";

/// One diagnostic, placed in the source by line and column, both from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

/// What compiling a draft found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Check {
    /// Errors and warnings, in source order. A draft with an error has no
    /// parameters or references.
    pub problems: Vec<Problem>,
    pub compiled: bool,
    /// Whether playback accepts its outputs. `problems` says what it refuses.
    pub plays: bool,
    /// The names its `param` lines declare, in source order.
    pub parameters: Vec<ParameterKey>,
    /// The module references it reads, each once, in selector order.
    pub references: Vec<ScriptModuleSelector>,
}

/// What a Script of a graph can use. One in a row of a Mod Matrix has no inputs and one
/// output.
pub(crate) fn dialect(graph: &GraphDefinition, node: NodeId, domain: ScriptDomain) -> Dialect {
    match domain {
        ScriptDomain::Control if graph.nodes.iter().any(|entry| entry.id == node) => {
            Dialect::Control
        }
        ScriptDomain::Control => Dialect::ModMatrix,
        ScriptDomain::AudioMono => Dialect::AudioMono,
        ScriptDomain::AudioStereo => Dialect::AudioStereo,
    }
}

/// A Script of an instrument, as a module or in a Mod Matrix row, after the graph that has it.
pub(crate) fn find(
    instance: &InstrumentInstance,
    node: NodeId,
) -> Option<(&GraphDefinition, &ScriptDefinition)> {
    [&instance.patch.graph, &instance.channel.inserts]
        .into_iter()
        .find_map(|graph| Some((graph, graph.script(node)?)))
}

/// Compiles a draft as the document's declaration reader does for the dialect.
pub(crate) fn check(dialect: Dialect, text: &str) -> Check {
    let control = matches!(dialect, Dialect::Control | Dialect::ModMatrix);
    let (program, diagnostics) = perty_script::compile(
        text,
        &perty_script::CompileOptions {
            control_ports: control,
            audio_rate: !control,
            ..Default::default()
        },
    );
    let problem = |diagnostic: &perty_script::Diagnostic| {
        let (line, column) = place(text, diagnostic.span.start);
        Problem {
            line,
            column,
            message: diagnostic.message.clone(),
        }
    };
    let problems: Vec<Problem> = diagnostics.iter().map(problem).collect();
    let Some(program) = program else {
        return Check {
            problems,
            ..Check::default()
        };
    };
    // A name the document does not take is reported, never skipped: the
    // Script would not run with it.
    let mut problems: Vec<Problem> = problems;
    let reported = problems.len();
    let mut refuse = |spelled: &str, why: String| {
        let (line, column) = text
            .find(spelled)
            .and_then(|at| u32::try_from(at).ok())
            .map_or((1, 1), |at| place(text, at));
        problems.push(Problem {
            line,
            column,
            message: format!("`{spelled}` cannot be stored: {why}"),
        });
    };
    let mut parameters = Vec::new();
    for param in &program.params {
        // The document's declaration reader refuses these, so the card
        // could not read the Script's parameters after Apply.
        if !param.min.is_finite()
            || !param.max.is_finite()
            || !param.default.is_finite()
            || !(param.min..=param.max).contains(&param.default)
        {
            refuse(
                param.name(),
                "its range must be finite and hold its default".to_owned(),
            );
            continue;
        }
        match ParameterKey::try_from(param.name().to_owned()) {
            Ok(key) => parameters.push(key),
            Err(error) => refuse(param.name(), error.to_string()),
        }
    }
    let mut references = BTreeSet::new();
    for input in &program.inputs {
        let perty_script::compile::SourceInput::Module {
            module,
            instance,
            member,
        } = input
        else {
            continue;
        };
        let spelled = format!("{module}-{instance}.{member}");
        let selector = ParameterKey::try_from(module.clone())
            .and_then(|module| Ok((module, ParameterKey::try_from(member.clone())?)))
            .map_err(|error| error.to_string())
            .and_then(|(module, member)| {
                ScriptModuleSelector::new(module, ScriptModuleInstance::new(*instance), member)
                    .map_err(|error| error.to_string())
            });
        match selector {
            Ok(selector) => {
                references.insert(selector);
            }
            Err(why) => refuse(&spelled, why),
        }
    }
    let refused = problems.len() > reported;
    let slots = match dialect {
        Dialect::Control => OutputSlots::FOUR,
        Dialect::AudioStereo => OutputSlots::STEREO,
        Dialect::ModMatrix | Dialect::AudioMono | Dialect::Note => OutputSlots::ONE,
    };
    let unplayed = refused_outputs(text, slots);
    problems.extend(unplayed.iter().map(problem));
    Check {
        problems,
        plays: !refused && unplayed.is_empty(),
        compiled: !refused,
        parameters: if refused { Vec::new() } else { parameters },
        references: if refused {
            Vec::new()
        } else {
            references.into_iter().collect()
        },
    }
}

/// The line and column, from 1, of a byte offset; an offset past the end
/// places at the end.
fn place(text: &str, offset: u32) -> (usize, usize) {
    let offset = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(text.len());
    let before = text.get(..offset).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

/// The outputs that other modules can read of a Script: the port and its name.
pub(crate) const fn outputs(domain: ScriptDomain) -> &'static [(&'static str, &'static str)] {
    match domain {
        ScriptDomain::Control => &[
            ("out", "Out 1"),
            ("out2", "Out 2"),
            ("out3", "Out 3"),
            ("out4", "Out 4"),
        ],
        ScriptDomain::AudioMono | ScriptDomain::AudioStereo => &[("out", "Out")],
    }
}

/// A reference as the source spells it, `flt-1.cutoff`.
pub(crate) fn spelling(selector: &ScriptModuleSelector) -> String {
    format!(
        "{}-{}.{}",
        selector.module().as_str(),
        selector.instance().as_u32(),
        selector.member().as_str()
    )
}

/// The lexical module name a node's type answers to in a Script, `flt`.
pub(crate) fn module_name(definition: &NodeDefinition) -> Option<&'static str> {
    module_name_of(&ParameterOwner::Native(definition).variant().ok()?)
}

/// The lexical module name of a native type name.
fn module_name_of(variant: &str) -> Option<&'static str> {
    presentation::script_module_prefix(variant)
}

/// The operations that make a Script hold a draft and its bindings: the
/// source, reserving the declared names it has not used before, and the
/// binding table when it changed. A binding the draft no longer uses is kept,
/// as the table holds authored rows.
pub(crate) fn operations(
    graph: &GraphDefinition,
    node: NodeId,
    definition: &ScriptDefinition,
    draft: &str,
    bindings: &BTreeMap<ScriptModuleSelector, ScriptBindingTarget>,
) -> Result<Vec<ProjectOperation>, Error> {
    let check = check(dialect(graph, node, definition.domain()), draft);
    let mut operations = Vec::new();
    if draft != definition.source().as_str() {
        let reserve_names = check
            .parameters
            .into_iter()
            .filter(|name| definition.parameters().get(name).is_none())
            .collect();
        operations.push(ProjectOperation::SetScriptSource {
            graph: GraphTarget::Existing(graph.id),
            node: NodeTarget::Existing(node),
            source: draft.to_owned().into(),
            reserve_names,
        });
    }
    let table = ScriptBindingTable::new(
        bindings
            .iter()
            .map(|(selector, target)| ScriptBinding {
                selector: selector.clone(),
                target: target.clone(),
            })
            .collect(),
    )?;
    if &table != definition.bindings() {
        operations.push(ProjectOperation::SetScriptBindings {
            graph: GraphTarget::Existing(graph.id),
            node: NodeTarget::Existing(node),
            bindings: table,
        });
    }
    Ok(operations)
}

/// A Script's bindings by reference.
pub(crate) fn bound(
    definition: &ScriptDefinition,
) -> BTreeMap<ScriptModuleSelector, ScriptBindingTarget> {
    definition
        .bindings()
        .rows()
        .iter()
        .map(|row| (row.selector.clone(), row.target.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
