//! Document-local inspection. A pin keeps an identity, never a copy of its values.
use super::{canvas::Palette, context::Instruments};
use crate::components::panels::inspector::{Mode, mode_menu, page, titled, window};
use crate::components::status::Message;
use crate::{document::Error, views::patch::PatchNames};
use pert_ui::{Property, PropertyGrid, ToolWindow, prelude::*};
use perty_project::{
    authoring::{
        operations::{GraphTarget, NodeTarget, ProjectOperation},
        revision::RevisionOrdinal,
    },
    identity::{InstrumentId, NodeId},
};
use std::rc::Rc;

mod bindings;
pub(super) mod instrument;
mod key_range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Instrument(InstrumentId),
    Module(InstrumentId, NodeId),
}

impl Target {
    fn instrument(self) -> InstrumentId {
        match self {
            Self::Instrument(id) | Self::Module(id, _) => id,
        }
    }
}

pub(super) type Follow = crate::components::panels::inspector::Follow<Target>;

pub(super) fn panel(
    ui: &Runtime,
    palette: &Rc<Palette>,
    instruments: &Instruments,
    revision: ReadSignal<RevisionOrdinal>,
) -> Result<(ToolWindow, Follow), RuntimeError> {
    let names = instruments.clone();
    let active = ReadSignal::combine(
        (&palette.active, &palette.selection.active()),
        move |(key, row)| {
            let instrument = names.resolve(key.as_deref())?;
            let node = row.as_deref().and_then(crate::views::graph::selection_node);
            Some(match node {
                Some(node) => Target::Module(instrument, node),
                None => Target::Instrument(instrument),
            })
        },
    )?;
    let mode = ui.signal(Mode::Follow);
    let follow = Follow::new(
        active,
        mode.clone(),
        palette.panels.clone(),
        |target, previous| match target {
            Target::Module(..) => true,
            Target::Instrument(id) => previous.map(Target::instrument) != Some(id),
        },
    );
    let shown = follow.shown()?;
    let actions = mode_menu(&palette.icons, &mode, shown.clone())?;
    let source =
        crate::components::panels::inspector::visible(ui, &palette.panels, &shown, &revision)?;
    let source = ReadSignal::combine(
        (&source, &palette.navigation.trace.read_only()),
        |(state, trace)| {
            state.map(|(target, revision)| {
                let routing = match target {
                    Target::Module(_, id) => trace.as_ref().is_some_and(|(node, _)| *node == id),
                    Target::Instrument(_) => false,
                };
                (target, revision, routing)
            })
        },
    )?;
    let weak = Rc::downgrade(palette);
    let body = Dynamic::new(source, move |cx, state| {
        let Some((target, _, routing)) = state else {
            return crate::components::panels::inspector::empty(
                "Select an instrument or a module.",
            );
        };
        let Some(palette) = weak.upgrade() else {
            return Label::new("Document closed").key("inspect-closed");
        };
        match target {
            Target::Instrument(id) => instrument(cx, &palette, *id),
            Target::Module(instrument, node) => module(cx, &palette, *instrument, *node, *routing),
        }
        .unwrap_or_else(|error| Label::new(error.to_string()).key("inspect-error"))
    });
    let window = window(&palette.icons, body.key("inspector-body"), actions);
    Ok((window, follow))
}

fn instrument(
    ui: &impl pert_ui::StateOwner,
    palette: &Palette,
    id: InstrumentId,
) -> Result<Element, Error> {
    let editor = palette
        .instruments
        .get(&Instruments::key(id))
        .ok_or("Instrument unavailable")?;
    let snapshot = editor.song.borrow().core.snapshot();
    editor.settings.element(ui, snapshot.document().data(), id)
}

/// The module's own description, saved when the field loses focus.
fn description(
    ui: &impl pert_ui::StateOwner,
    palette: &Palette,
    owner: &super::SongOwner,
    graph: perty_project::identity::GraphId,
    node: NodeId,
    held: &str,
) -> Property {
    let text = ui.signal(held.to_owned());
    let (owner, status) = (owner.clone(), palette.action_status.clone());
    let (field, held) = (text.clone(), held.to_owned());
    let editor = pert_ui::TextArea::new(text)
        .style(pert_ui::TextStyle::Body)
        .normalize(Ok)
        .on_save(move |_, value| {
            let saved = owner
                .borrow_mut()
                .apply(ProjectOperation::SetNodeDescription {
                    graph: GraphTarget::Existing(graph),
                    node: NodeTarget::Existing(node),
                    description: value.to_owned(),
                });
            match saved {
                Ok(()) => status.set(Message::default()),
                Err(error) => {
                    status.set(Message::error(error))?;
                    field.set(held.clone())
                }
            }
        });
    Property::new("description", "Description", editor.key("value"))
}

fn module(
    ui: &impl pert_ui::StateOwner,
    palette: &Palette,
    instrument: InstrumentId,
    id: NodeId,
    show_routing: bool,
) -> Result<Element, Error> {
    let editor = palette
        .instruments
        .get(&Instruments::key(instrument))
        .ok_or("Instrument unavailable")?;
    let snapshot = editor.song.borrow().core.snapshot();
    let data = snapshot.document().data();
    let instance = data
        .instruments
        .iter()
        .find(|i| i.id == instrument)
        .ok_or("Instrument removed")?;
    let voice = &instance.patch.graph;
    let inserts = &instance.channel.inserts;
    let (graph, node) = [voice, inserts]
        .into_iter()
        .find_map(|graph| {
            graph
                .nodes
                .iter()
                .find(|node| node.id == id)
                .map(|node| (graph, node))
        })
        .ok_or("Module removed. Choose Follow selection in the inspector menu.")?;
    let ordered = instance
        .channel
        .insert_order
        .iter()
        .filter_map(|key| inserts.nodes.iter().find(|n| n.id == *key));
    let names = PatchNames::for_patch(voice, ordered)?;
    let mut spec = crate::views::module::ModuleSpec::read(node)?;
    spec.kind = names.kind(id).ok_or("Missing module type")?.clone();
    let outline = editor.modules.borrow();
    let mut cables = Vec::new();
    let instrument_key = Instruments::key(instrument);
    let can_navigate = palette
        .active
        .map(move |key| key.as_ref() == Some(&instrument_key))?;
    for edge in graph
        .edges
        .iter()
        .filter(|e| e.from.node == id || e.to.node == id)
    {
        let far = if edge.from.node == id {
            edge.to.node
        } else {
            edge.from.node
        };
        let nav = palette.navigation.clone();
        let edge_id = edge.id;
        let fixture = editor.song.borrow().case.as_ref().is_some_and(|case| {
            case.cable.graph == graph.id && case.cable.from == edge.from && case.cable.to == edge.to
        });
        let status = if fixture {
            "Reference fixture rendered this route. Current patch execution is unverified."
        } else {
            "Execution support unverified for this patch"
        };
        let link = pert_ui::Link::new(names.connection(&edge.from, &edge.to)?, move |_| {
            nav.follow_cable(far, edge_id)
        })
        .enabled(can_navigate.clone())
        .key(format!("edge-{}", edge_id.as_u64()));
        cables.push(Tooltip::new(link, status).key(format!("route-{}", edge_id.as_u64())));
    }
    let property = |key: &str, label: &str, text: String| {
        Property::new(key, label.to_owned(), Label::new(text).key("value"))
    };
    let mut identity = vec![property(
        "instrument-name",
        "Instrument",
        instance.name.clone(),
    )];
    identity.extend(spec.kind.identity());
    let mut technical = vec![
        property("variant", "Type", spec.kind.variant().to_owned()),
        property(
            "instrument-id",
            "Instrument ID",
            instrument.as_u64().to_string(),
        ),
        property("patch", "Patch ID", instance.patch.id.as_u64().to_string()),
        property("graph", "Graph ID", graph.id.as_u64().to_string()),
        property("node", "Node ID", id.as_u64().to_string()),
    ];
    if let Some(position) = instance
        .channel
        .insert_order
        .iter()
        .position(|node| *node == id)
    {
        identity.push(property(
            "order",
            "Insert position",
            (position + 1).to_string(),
        ));
    }
    let layouts = crate::views::patch::saved_positions(data, instance);
    if let Some(saved) = layouts.iter().find(|layout| layout.node == id) {
        technical.push(property(
            "position",
            "Saved X, Y",
            format!(
                "{}, {}",
                saved.position.x.as_f32(),
                saved.position.y.as_f32()
            ),
        ));
    }
    let metadata = vec![
        PropertyGrid::new([description(
            ui,
            palette,
            &editor.song,
            graph.id,
            id,
            &node.description,
        )])
        .key("module-notes"),
        PropertyGrid::new(identity).key("identity"),
        Collapsible::new(
            "Project details",
            PropertyGrid::new(technical).key("identifiers"),
        )
        .expanded(false)
        .key("project-details"),
    ];
    let title = format!(
        "{} · {} · Node {}",
        names.module(id)?,
        instance.name,
        id.as_u64()
    );
    spec.inspect(
        ui,
        &outline,
        &editor.song,
        &palette.action_status,
        crate::views::module::ModuleContext {
            id,
            title,
            cables,
            metadata,
            native: serde_json::to_string_pretty(node)?,
            show_routing,
        },
    )
}
