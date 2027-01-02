//! Compact inline YAMS editor for a Control Script hosted inside a Mod Grid.
use crate::components::{status::Message, toolbar};
use crate::document::Error;
use crate::scripting::script::check;
use crate::song::Song;
use pert_ui::{Button, Column, Element, Label, ReadSignal, Row, Runtime, TextArea, prelude::*};
use perty_project::{
    authoring::{
        operations::{GraphTarget, NodeTarget, ProjectOperation},
        revision::ProjectSnapshot,
    },
    graph::NodeDefinition,
    identity::{GraphId, NodeId},
    mod_grid::{ModGridConfig, unsupported_script_input},
};
use perty_script::completion::Dialect;
use std::{cell::RefCell, rc::Rc};

pub(in crate::views::module) fn find_mod_grid_script(
    snapshot: &ProjectSnapshot,
    node: NodeId,
) -> Option<(GraphId, String)> {
    snapshot
        .document()
        .data()
        .mod_grids
        .iter()
        .find_map(|grid| {
            let candidate = grid.data();
            candidate.nodes.iter().find_map(|entry| {
                if entry.id != node {
                    return None;
                }
                let ModGridConfig::Module { definition } = &entry.config else {
                    return None;
                };
                let NodeDefinition::Script(script) = definition.as_ref() else {
                    return None;
                };
                Some((candidate.id, script.source().as_str().to_owned()))
            })
        })
}

/// Validates a Mod Grid Control Script's source using both the Control YAMS compiler and
/// the shared Mod Grid input admission check.
pub(in crate::views::module) fn diagnostics(source: &str) -> String {
    let res = check(Dialect::Control, source);
    if let Some(first) = res.problems.first() {
        return format!(
            "Line {}, column {}: {}",
            first.line, first.column, first.message
        );
    }
    if !res.compiled {
        return "Control Script did not compile".into();
    }
    let (program, _) = perty_script::compile(
        source,
        &perty_script::CompileOptions {
            control_ports: true,
            audio_rate: false,
            ..Default::default()
        },
    );
    if let Some(program) = program {
        for input in &program.inputs {
            if let Some(reason) = unsupported_script_input(input) {
                return format!("Refused in Mod Grid: reads {reason}");
            }
        }
    }
    "Saved Control Script compiled".into()
}

pub(in crate::views::module) fn editor(
    ui: &mut Runtime,
    owner: &Rc<RefCell<Song>>,
    status: &crate::console::EditorStatus,
    node: NodeId,
) -> Result<Option<Element>, Error> {
    let Some((graph, source)) = find_mod_grid_script(&owner.borrow().core.snapshot(), node) else {
        return Ok(None);
    };
    let buffer = owner.borrow().note_drafts.open(ui, node, &source)?;
    let changes = ReadSignal::combine(
        (&buffer.text.read_only(), &buffer.saved.read_only()),
        |(text, saved)| text != saved,
    )?;
    let apply = {
        let (owner, status, pending) = (owner.clone(), status.clone(), buffer.clone());
        toolbar::explained(
            "apply-mod-script",
            Button::new("Apply", move |_| {
                let text = pending.text.get()?;
                let base = pending.base.get()?;
                let current = find_mod_grid_script(&owner.borrow().core.snapshot(), node);
                match current {
                    None => return status.set(Message::error("Control Script removed")),
                    Some((_, saved)) if saved != base => {
                        return status.set(Message::error(
                            "Field changed during editing. Reload before saving.",
                        ));
                    }
                    Some(_) => {}
                }
                let checked = check(Dialect::Control, &text);
                let op = ProjectOperation::SetScriptSource {
                    graph: GraphTarget::Existing(graph),
                    node: NodeTarget::Existing(node),
                    source: text.clone().into(),
                    reserve_names: checked.parameters,
                };
                match owner.borrow_mut().apply(op) {
                    Ok(()) => {
                        pending.saved.set(text.clone())?;
                        pending.base.set(text)?;
                        status.set(Message::default())
                    }
                    Err(error) => status.set(Message::error(error)),
                }
            })
            .enabled(changes.clone()),
            "Save the Control Script source to the project",
        )
    };
    let revert = {
        let (owner, status, pending) = (owner.clone(), status.clone(), buffer.clone());
        toolbar::explained(
            "reload-mod-script",
            Button::new("Reload", move |_| {
                let snapshot = owner.borrow().core.snapshot();
                let Some((_, saved)) = find_mod_grid_script(&snapshot, node) else {
                    return status.set("Control Script removed".into());
                };
                pending.saved.set(saved.clone())?;
                pending.base.set(saved.clone())?;
                pending.text.set(saved)?;
                status.set(Message::default())
            }),
            "Discard the changes and read the project's Control Script again",
        )
    };
    let feedback = buffer.saved.map(|saved| diagnostics(saved))?;
    Ok(Some(
        Column::new([
            TextArea::new(buffer.text).key("mod-script-source"),
            Row::new([apply, revert]).gap(4).key("mod-script-actions"),
            Label::new(ReadSignal::combine(
                (&changes, &feedback),
                |(dirty, feedback)| {
                    if *dirty {
                        "Unapplied changes".to_owned()
                    } else {
                        feedback.clone()
                    }
                },
            )?)
            .key("mod-script-diagnostics"),
        ])
        .gap(2)
        .key("mod-script-editor"),
    ))
}

#[cfg(test)]
mod tests;
