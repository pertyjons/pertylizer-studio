//! Cards and tree rows for a node, from its fields and their plan.
use super::spec::{Extension, ModuleSpec};
use super::{
    binding::{Control, Live, Target, control},
    cell::{Marks, NumberCell},
    editor,
    field::{self, Field, Readout},
    number::{NumberValue, Place},
    plan::{self, Plan, Section},
    routes::{self, Choices, Scope},
};
use crate::components::toolbar;
use crate::{
    components::ProgressiveKnob,
    document::{Error, app_error},
    song::Song,
    views::outline::{OutlineContent, PortLinks, RowStyle},
};
use pert_ui::{
    Collapsible, ColumnMinimum, Dynamic, Grid, TextSource, Toggle, Tooltip, Track,
    parameter::Parameter, prelude::*,
};
use pert_ui_extras::{ArcOrigin, Knob};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// What modulates a card's fields, by field key, `cutoff`.
#[derive(Default)]
pub(in crate::views) struct Links {
    /// Incoming cables.
    pub cables: Vec<(String, PortLinks)>,
    /// The fields Mod Matrix routes target, as they change.
    pub routed: Option<pert_ui::ReadSignal<Vec<String>>>,
    pub mixer: Option<crate::views::outline::MixerLink>,
}

impl Links {
    fn of(&self, key: &str) -> Option<&PortLinks> {
        self.cables
            .iter()
            .find(|(field, _)| field == key)
            .map(|(_, links)| links)
    }
}

pub(in crate::views) struct ModulePanel {
    pub content: Element,
    pub title: TextSource,
    pub fields: Vec<(String, OutlineContent)>,
}

/// One field with the controls that edit it.
pub(super) struct Part {
    pub target: Target,
    /// The address relative to the node, `segments/2/level`.
    pub name: String,
    key: String,
    label: String,
    caption: String,
    help: TextSource,
    hint: TextSource,
    readout: Readout,
    pub control: Control,
    travel: Option<field::Travel>,
    /// A whole number whose declared travel is short enough for a dial. Read
    /// from the register, not the bound value, so a typed value outside the
    /// travel does not change the control when the document is reopened.
    dialled: bool,
}

mod controls;
mod layout;
mod project;
use layout::{holds, sections};
pub(crate) use project::project_parameters;

/// The controls of one effect outside the canvas, as its card shows them.
pub(crate) fn controls(
    ui: &mut Runtime,
    owner: &Rc<RefCell<Song>>,
    node: &perty_project::graph::GraphNode,
    live: &mut Live,
) -> Result<Element, Error> {
    let spec = ModuleSpec::read(node)?;
    let name = spec.kind.name().to_owned();
    Ok(panel(ui, owner, spec, &name, Links::default(), None, live)?.content)
}

pub(in crate::views) fn panel(
    ui: &mut Runtime,
    owner: &Rc<RefCell<Song>>,
    spec: ModuleSpec<'_>,
    name: &str,
    links: Links,
    scope: Option<&Scope<'_>>,
    live: &mut Live,
) -> Result<ModulePanel, Error> {
    let status = owner.borrow().editor_status(ui);
    // A history rebuild supplies new parameter bindings. Remount the inner
    // controls even when the tree retains its keyed rows. The "row" slot
    // keeps the workspace path independent of this local mount key.
    let revision = owner.borrow().core.snapshot().revision().ordinal();
    let links = Rc::new(links);
    let mut content = Vec::new();
    let mut tree = Vec::new();
    let mut title = TextSource::from(name.to_owned());

    for group in spec.groups {
        let root = group.slot.is_none();
        let path = group.prefix();
        // A root Script's source and bindings are edited in the Script editor when in a patch,
        // or inline when hosted in a Mod Grid.
        if root && matches!(spec.extension, Extension::Script) {
            if let Some(edit) = scope.and_then(|s| s.edit.clone()) {
                let id = group.node;
                content.push(toolbar::explained(
                    "edit-script",
                    pert_ui::Button::new("Edit source", move |_| edit(id)),
                    "Open this Script in the Script editor",
                ));
            } else if let Some(inline) =
                editor::grid::mod_script::editor(ui, owner, &status, group.node)?
            {
                content.push(inline);
            }
        }
        let matrix = match (&spec.extension, scope) {
            (Extension::Matrix(matrix), Some(scope)) if root => {
                Some((*matrix, Rc::new(Choices::new(scope)?), scope))
            }
            _ => None,
        };
        let fields = match group.fields {
            Ok(mut fields) => {
                if let Some((_, choices, scope)) = &matrix {
                    choices.apply(&mut fields, scope);
                }
                fields
            }
            // A Script that does not compile has no fields until it does.
            Err(error) => {
                let subject = if !root || matches!(spec.extension, Extension::Script) {
                    "Script parameters"
                } else {
                    "Module parameters"
                };
                let text = format!("{subject}: {error}");
                content.push(
                    Label::new(text.clone()).key(format!("declaration-{}", group.node.as_u64())),
                );
                tree.push((
                    format!("{path}declaration"),
                    OutlineContent::Text(text.into()),
                ));
                continue;
            }
        };
        let plan = plan::plan(&fields);
        let mut parts = Vec::new();

        for field in fields {
            let mut part = Part::bind(ui, owner, group.node, &status, field, live)?;
            part.target.mixer.clone_from(&links.mixer);
            parts.push(part);
        }
        if let Some(shape) = parts.iter().find(|part| part.key == "waveform")
            && let Control::Choice { choice, .. } = &shape.control
        {
            title = titled(name, &choice.parameter)?;
        }
        let mut editors = Vec::new();
        let mut hidden = Vec::new();
        let unused = scope.map_or_else(Vec::new, |s| editor::unused_inputs(s.graph, group.node));
        for registered in spec.editors.iter().filter(|_| root) {
            let Some(anchor) = parts.iter().position(|part| part.name == registered.anchor) else {
                continue;
            };
            let Some(section) = plan.sections.iter().position(|s| holds(s, anchor)) else {
                continue;
            };
            let fields = editor::Fields(
                parts
                    .iter()
                    .map(|part| (part.name.as_str(), &part.control, &part.target))
                    .filter(|(name, ..)| !unused.iter().any(|unused| unused == name))
                    .collect(),
            );
            if let Some(shown) = editor::build(ui, registered.kind, &fields, plan.columns, live)? {
                editors.push((section, shown));
                hidden.push(registered.hides);
            }
        }
        if let Some((definition, choices, scope)) = matrix
            && let Some(anchor) = parts.iter().position(|part| routes::hides(&part.name))
            && let Some(section) = plan.sections.iter().position(|s| holds(s, anchor))
        {
            let at = &parts[anchor].target;
            if let Some(list) = routes::list(&parts, choices, definition, scope, at)? {
                editors.push((section, list));
                hidden.push(routes::hides);
            }
        }
        let prefix = path.replace('/', "-");
        if let Some(slot) = group.slot
            && !parts.is_empty()
        {
            content.push(
                Label::new(format!("Slot {}", slot.as_u16() + 1))
                    .style(pert_ui::TextStyle::Caption)
                    .key(format!("{prefix}heading")),
            );
        }
        content.extend(sections(
            &parts,
            &plan,
            Some(&links),
            &prefix,
            &hidden,
            editors,
            super::cell::minimum(),
        )?);
        // An LFO keeps both its rate and its division. Sync says which applies.
        if matches!(spec.extension, Extension::Cycle)
            && let Some(sync) = parts.iter().find(|part| part.key == "tempo_sync")
            && let Control::Switch(bound) = &sync.control
        {
            let source = bound.parameter.snapshot().map(|state| {
                let field = if state.base { "Div" } else { "Rate" };
                format!("Speed set by {field}")
            })?;
            content.push(
                Label::new(source)
                    .style(pert_ui::TextStyle::Caption)
                    .key("cycle-source"),
            );
        }
        for part in parts {
            let row_key = format!("row-{}", revision.as_u64());
            let links = links.clone();
            let part = Rc::new(part);
            tree.push((
                format!("{path}{}", part.name),
                part.outline(Some(links), row_key),
            ));
        }
    }
    content.push(crate::views::outline::field_diagnostic(&status)?);
    Ok(ModulePanel {
        content: Column::new(content).gap(8).key("content"),
        title,
        fields: tree,
    })
}

/// A heading that follows the module's selected shape.
fn titled(
    name: &str,
    choice: &Parameter<pert_ui::parameter::ChoiceId>,
) -> Result<TextSource, Error> {
    let labels: BTreeMap<_, _> = choice
        .spec()?
        .options()
        .iter()
        .map(|option| (option.id().clone(), option.label().to_owned()))
        .collect();
    let name = name.to_owned();
    Ok(choice
        .snapshot()
        .map(move |state| {
            labels
                .get(&state.base)
                .map_or_else(|| name.clone(), |label| format!("{name} · {label}"))
        })?
        .into())
}
