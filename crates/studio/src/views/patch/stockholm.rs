//! Project a converted instrument's voice graph and ordered inserts into both views.
use super::super::graph::land;
use super::*;
use crate::{
    document::Error,
    song::Song,
    views::{
        module,
        module::{ModuleSpec, Socket},
        ports::{Signal, socket_key},
    },
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use perty_project::{
    authoring::presentation::{self, PortDirection},
    document::InstrumentInstance,
    editor::NodeLayout,
    graph::{GraphEdge, GraphEndpoint, NodeDefinition},
};

/// What each cable carries: what its source declares, else what its target
/// takes. A socket the type does not declare carries what the declared sockets
/// at its cables' other ends agree on, so the answer does not depend on the
/// order of the edges. Without a declared neighbour, or with conflicting ones,
/// it is drawn as audio.
fn signals(sockets: &BTreeMap<NodeId, Vec<Socket>>, edges: &[&GraphEdge]) -> Vec<Signal> {
    let declared = |ep: &GraphEndpoint, side: PortDirection| {
        sockets.get(&ep.node).and_then(|list| {
            list.iter()
                .find(|s| {
                    s.name == presentation::socket_key(ep.port.as_str()) && s.port.direction == side
                })
                .map(|s| s.port.signal)
        })
    };
    let output = |side| matches!(side, PortDirection::Output);
    let mut evidence: BTreeMap<(NodeId, bool, &str), Vec<Signal>> = BTreeMap::new();
    for edge in edges {
        let ends = [
            (
                &edge.from,
                PortDirection::Output,
                &edge.to,
                PortDirection::Input,
            ),
            (
                &edge.to,
                PortDirection::Input,
                &edge.from,
                PortDirection::Output,
            ),
        ];
        for (here, side, there, other) in ends {
            if declared(here, side).is_some() {
                continue;
            }
            let found = evidence
                .entry((here.node, output(side), here.port.as_str()))
                .or_default();
            if let Some(signal) = declared(there, other)
                && !found.contains(&signal)
            {
                found.push(signal);
            }
        }
    }
    let inferred = |ep: &GraphEndpoint, side| match evidence
        .get(&(ep.node, output(side), ep.port.as_str()))
        .map(Vec::as_slice)
    {
        Some([signal]) => Some(*signal),
        _ => None,
    };
    edges
        .iter()
        .map(|edge| {
            declared(&edge.from, PortDirection::Output)
                .or_else(|| declared(&edge.to, PortDirection::Input))
                .or_else(|| inferred(&edge.from, PortDirection::Output))
                .or_else(|| inferred(&edge.to, PortDirection::Input))
                .unwrap_or(Signal::Audio)
        })
        .collect()
}

/// The shared module navigation and Script editor.
pub(crate) struct Surroundings<'a> {
    pub monitor: &'a MonitorCard,
    pub navigation: &'a crate::views::outline::ModuleNavigation,
    pub edit: Option<module::EditScript>,
    /// Where the document's saved positions lie on this canvas.
    pub origin: Origin,
}

pub(crate) fn instrument(
    ui: &mut Runtime,
    owner: Rc<RefCell<Song>>,
    instrument: &InstrumentInstance,
    layouts: &[NodeLayout],
    around: Surroundings<'_>,
) -> Result<GraphCanvas<Patch>, Error> {
    let Surroundings {
        monitor,
        navigation,
        edit,
        origin,
    } = around;
    let selection = navigation.selection.clone();
    let voice = &instrument.patch.graph;
    let inserts = &instrument.channel.inserts;
    let ordered_inserts = instrument
        .channel
        .insert_order
        .iter()
        .map(|id| {
            inserts
                .nodes
                .iter()
                .find(|n| n.id == *id)
                .ok_or("Missing ordered insert")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let all_nodes = voice.nodes.iter().chain(ordered_inserts.iter().copied());
    let names = PatchNames::for_patch(voice, ordered_inserts.iter().copied())?;
    let mut sockets = BTreeMap::new();
    for node in all_nodes.clone() {
        sockets.insert(
            node.id,
            names
                .kind(node.id)
                .ok_or("Missing module type")?
                .sockets()?,
        );
    }
    let edges: Vec<&GraphEdge> = voice.edges.iter().chain(&inserts.edges).collect();
    let signals = signals(&sockets, &edges);
    let mut scene = Scene::default();
    for (edge, signal) in edges.iter().zip(signals) {
        let mut end = |ep: &GraphEndpoint, side| -> Result<Endpoint, Error> {
            let list = sockets.entry(ep.node).or_default();
            Ok(Endpoint::new(
                ep.node,
                land(
                    list,
                    presentation::socket_key(ep.port.as_str()),
                    side,
                    signal,
                )?,
            ))
        };
        let from = end(&edge.from, PortDirection::Output)?;
        let to = end(&edge.to, PortDirection::Input)?;
        scene.cables.push(Cable {
            signal: from.port.signal,
            from,
            to,
            id: edge.id,
        });
    }

    let mut addresses = Vec::new();
    // The matrices' routes follow their slot fields, so marks on other
    // cards change with each edit rather than at the next rebuild.
    let order: Rc<[NodeId]> = all_nodes.clone().map(|n| n.id).collect();
    let routes = ui.signal(
        crate::scripting::matrix::routes(voice)
            .into_iter()
            .chain(crate::scripting::matrix::routes(inserts))
            .collect::<Vec<_>>(),
    );
    for node in all_nodes.clone() {
        let NodeDefinition::ModMatrix(matrix) = &node.definition else {
            continue;
        };
        let slots = matrix.slots().iter().map(|entry| entry.position);
        for slot in slots.chain(matrix.free_slot()) {
            for end in crate::scripting::matrix::End::BOTH {
                let (list, order, matrix) = (routes.clone(), order.clone(), node.id);
                let sync: crate::song::FieldSync = Rc::new(move |value| {
                    let mut followed = Ok(());
                    list.update(|list| {
                        followed = crate::scripting::matrix::follow(
                            list, &order, matrix, slot, end, value,
                        );
                    })?;
                    followed.map_err(crate::document::app_error)
                });
                owner.borrow().watch_field(node.id, &end.path(slot), &sync);
                scene.live.keep(sync);
            }
        }
    }
    let shown_route = ui.signal(None);
    for node in all_nodes.clone() {
        let id = node.id;
        let name = names.module(node.id)?;
        let order = instrument
            .channel
            .insert_order
            .iter()
            .position(|id| *id == node.id);
        let spec = ModuleSpec::read(node)?;
        let node_sockets = sockets.remove(&id).unwrap_or_default();
        let mut links = scene.links(id, &node_sockets, navigation, |node| {
            names
                .kind(node)
                .and_then(|kind| kind.info)
                .map(|m| m.category)
        });
        let graph = if order.is_some() { inserts } else { voice };
        let variant = spec.kind.variant().to_owned();
        links.routed = Some(routes.read_only().map(move |list| {
            list.iter()
                .filter_map(crate::scripting::matrix::RouteEnds::field)
                .filter(|(node, _)| *node == id)
                .map(|(_, key)| module::part_key(&variant, key))
                .collect::<Vec<_>>()
        })?);
        let show: Option<module::ShowRoute> =
            matches!(node.definition, NodeDefinition::ModMatrix(_)).then(|| {
                let (selection, card, shown) = (
                    selection.clone(),
                    crate::views::graph::selection_key(id),
                    shown_route.clone(),
                );
                Rc::new(move |slot| {
                    shown.set(Some((id, slot)))?;
                    selection.set_active(Some(card.clone()))
                }) as module::ShowRoute
            });
        let scope = module::Scope {
            graph,
            names: &names,
            show,
            edit: edit.clone(),
        };
        let chrome = chrome(&navigation.icons, name, &spec.kind);
        let mut panel =
            module::panel(ui, &owner, spec, name, links, Some(&scope), &mut scene.live)?;
        if let Some(plot) = (monitor.card)(ui, node)? {
            use pert_ui::{Column, IntoElement};
            panel.content = Column::new([plot, panel.content]).gap(6).key("content");
        }
        let frame = scene.frame(ui, id, chrome, panel, &node_sockets)?;
        for socket in &node_sockets {
            addresses.push((
                Endpoint::new(id, socket.port),
                graph.id,
                GraphEndpoint {
                    node: node.id,
                    port: socket.name.clone().try_into()?,
                },
            ));
        }
        let outputs = routes.read_only().map(move |list| {
            list.iter()
                .filter_map(crate::scripting::matrix::RouteEnds::socket)
                .filter(|(node, _)| *node == id)
                .map(|(_, port)| socket_key(PortDirection::Output, port))
                .collect::<Vec<_>>()
        })?;
        scene.push(id, frame.routed(outputs));
    }
    let patch = Patch {
        instrument: instrument.id,
        menus: monitor.menus.clone(),
        notice: monitor.notice.clone(),
        song: owner,
        sockets: addresses,
        routes: routes.read_only(),
        shown_route,
    };
    Ok(GraphCanvas::new(patch, scene, navigation, origin, layouts)?)
}

#[cfg(test)]
mod tests;
