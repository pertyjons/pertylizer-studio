//! Structural edits and saved card positions.
mod monitor;

pub(super) enum Edit<'a> {
    Command(&'a str),
    Connect(perty_project::authoring::operations::GraphConnection),
    Monitor(perty_project::graph::GraphEndpoint),
}

use super::*;

/// The edits that save an instrument's module positions as the canvas shows
/// them. `added` is a module that an earlier operation of the same edit adds.
fn placement(
    memory: &CanvasMemory<perty_project::authoring::operations::GraphConnection>,
    data: &ProjectCandidate,
    instance: &InstrumentInstance,
    added: Option<(GraphTarget, Point)>,
) -> Result<Vec<ProjectOperation>, Error> {
    let saved = crate::views::patch::saved_positions(data, instance);
    let mut edits = memory.position_edits(&saved, |node, position| {
        let graph = [&instance.patch.graph, &instance.channel.inserts]
            .into_iter()
            .find(|graph| graph.nodes.iter().any(|n| n.id == node))?;
        Some(ProjectOperation::Editor(EditorEdit::SetNodePosition {
            graph: GraphTarget::Existing(graph.id),
            node: NodeTarget::Existing(node),
            position,
        }))
    })?;
    if let Some((graph, point)) = added {
        edits.push(ProjectOperation::Editor(EditorEdit::SetNodePosition {
            graph,
            node: NodeTarget::AddedBy(OperationPosition::new(0)),
            position: memory.saved_at(point)?,
        }));
    }
    Ok(edits)
}

impl Palette {
    pub(in crate::app) fn arrange(&self, editor: &InstrumentEditor) -> Result<(), Error> {
        let snapshot = editor.song.borrow().core.snapshot();
        let data = snapshot.document().data();
        let instance = data
            .instruments
            .iter()
            .find(|item| item.id == editor.id)
            .ok_or("Instrument removed")?;
        let edges = instance
            .patch
            .graph
            .edges
            .iter()
            .chain(&instance.channel.inserts.edges)
            .map(|edge| (edge.from.node, edge.to.node));
        let inserts = instance
            .channel
            .insert_order
            .windows(2)
            .map(|pair| (pair[0], pair[1]));
        let positions = editor.memory.arranged(edges.chain(inserts))?;
        // Commit the entire proposal before moving any live card.
        let proposed = editor.memory.fork();
        for &(id, point) in &positions {
            proposed.place_at(id, point);
        }
        let edits = placement(&proposed, data, instance, None)?;
        if !edits.is_empty() {
            editor.song.borrow_mut().apply_all(AtomicEdit::new(edits))?;
        }
        editor
            .actions
            .set(Some(crate::views::graph::CanvasAction::Arrange(positions)))?;
        Ok(())
    }

    /// Saves where the canvas shows an instrument's modules.
    pub(super) fn save_positions(&self, instrument: &str) -> Result<(), Error> {
        let editor = self
            .instruments
            .get(instrument)
            .ok_or("Instrument closed")?;
        let snapshot = editor.song.borrow().core.snapshot();
        let data = snapshot.document().data();
        let instance = data
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .ok_or("Instrument removed")?;
        let edits = placement(&editor.memory, data, instance, None)?;
        if edits.is_empty() {
            return Ok(());
        }
        editor.song.borrow_mut().apply_all(AtomicEdit::new(edits))
    }

    pub(super) fn apply_action(
        &self,
        ui: &mut Runtime,
        instrument: &str,
        action: Edit<'_>,
        position: Option<Point>,
    ) -> Result<(), Error> {
        let kind = match &action {
            Edit::Command(kind) => *kind,
            Edit::Connect(_) => "connect",
            Edit::Monitor(_) => "signal_monitor",
        };
        self.action_status.set(String::new())?;
        let editor = self
            .instruments
            .get(instrument)
            .ok_or("Select an instrument first")?;
        let root = self.root.borrow().clone().ok_or("Studio is closed")?;
        let host = ui
            .find_descendant(&root, &format!("slot-{instrument}"))?
            .ok_or("Canvas closed")?;
        let mut song = editor.song.borrow_mut();
        let initial = song.core.snapshot();
        let instance = initial
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .ok_or("Instrument removed")?;
        let voice = &instance.patch.graph;
        let data = initial.document().data();
        let mut spot = None;
        if let Some(address) = kind.strip_prefix("reset/") {
            let (root, address) = address.split_once('/').ok_or("Unknown reset address")?;
            let (node, path) = address.split_once('/').ok_or("Unknown field")?;
            let root = root.parse::<u64>()?.try_into()?;
            let node = node.parse::<u64>()?.try_into()?;
            let source = voice
                .nodes
                .iter()
                .chain(&instance.channel.inserts.nodes)
                .find(|n| n.id == root)
                .ok_or("Module removed")?;
            let reset = crate::views::module::ModuleSpec::read(source)?
                .resets()
                .into_iter()
                .find(|f| f.node == node && f.path.strip_prefix('/') == Some(path))
                .ok_or("Parameter no longer available for reset")?;
            song.write_module_field(
                initial.revision().expected(),
                node,
                &reset.path,
                &reset.token,
            )?;
            drop(song);
            crate::song::follow_field(&editor.song, node, &reset.path)?;
            self.selection
                .set_active(Some(crate::views::graph::selection_key(root)))?;
            return Ok(());
        } else if kind == "connect" || kind.starts_with("connect/") {
            let cable = match action {
                Edit::Connect(cable) => cable,
                _ => {
                    use perty_project::{
                        authoring::operations::GraphConnection, graph::GraphEndpoint,
                    };
                    let parts = kind.split('/').collect::<Vec<_>>();
                    let ["connect", graph, from, out, to, input] = parts.as_slice() else {
                        return Err("Missing connection endpoints".into());
                    };
                    let endpoint = |node: &str, port: &str| -> Result<GraphEndpoint, Error> {
                        Ok(GraphEndpoint {
                            node: node.parse()?,
                            port: port.to_owned().try_into()?,
                        })
                    };
                    GraphConnection {
                        graph: graph.parse()?,
                        from: endpoint(from, out)?,
                        to: endpoint(to, input)?,
                    }
                }
            };
            if cable.graph != voice.id {
                return Err(crate::song::VOICE_PORTS_REQUIRED.into());
            }
            song.connect(cable)?;
        } else if let Some(edge) = kind.strip_prefix("disconnect-") {
            let id = voice
                .edges
                .iter()
                .find(|e| e.id.as_u64().to_string() == edge)
                .ok_or("Cable removed")?
                .id;
            song.apply(ProjectOperation::Graph(GraphEdit::Disconnect {
                graph: voice.id,
                edge: id,
            }))?;
        } else {
            let (kind, map) = match kind.strip_prefix("sampler/") {
                Some(id) => ("sampler", Some(id.parse::<u64>()?.try_into()?)),
                None => (kind, None),
            };
            let module = presentation::module(kind).ok_or("Unknown module type")?;
            let factory = creation::factory(kind, map)?;
            let graph = match module.instrument_graph {
                Some(InstrumentGraph::Patch) => voice.id,
                Some(InstrumentGraph::Channel) => instance.channel.inserts.id,
                None => return Err("Module has no instrument destination".into()),
            };
            spot = position.or(editor.memory.free_spot()?);
            let mut edits = vec![ProjectOperation::AddNode {
                graph: GraphTarget::Existing(graph),
                draft: NodeDraft {
                    description: String::new(),
                    factory,
                },
            }];
            let added = spot.map(|spot| (GraphTarget::Existing(graph), spot));
            edits.extend(placement(&editor.memory, data, instance, added)?);
            // A Script does not compile without the seed.
            if kind == "script" {
                edits.extend(crate::app::seed::missing(&initial));
            }
            let edit = if let Edit::Monitor(source) = action {
                edits.push(monitor::branch(GraphTarget::Existing(graph), source)?);
                let edit = AtomicEdit::new(edits);
                monitor::preflight(&initial, instance, &edit)?;
                edit
            } else {
                AtomicEdit::new(edits)
            };
            song.apply_all(edit)?;
        }
        let updated = song.core.snapshot();
        drop(song);
        if updated.revision() == initial.revision() {
            return Ok(());
        }
        let added = updated
            .document()
            .data()
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .and_then(|updated_instance| {
                updated_instance
                    .patch
                    .graph
                    .nodes
                    .iter()
                    .chain(&updated_instance.channel.inserts.nodes)
                    .find(|n| {
                        !voice
                            .nodes
                            .iter()
                            .chain(&instance.channel.inserts.nodes)
                            .any(|old| old.id == n.id)
                    })
            })
            .map(|n| n.id);
        if let (Some(node), Some(point)) = (added, spot) {
            editor.memory.place_at(node, point);
        }
        self.settle(ui, instrument, editor, &updated, added, &host)
    }

    /// Projects the instrument again after a structural edit committed, and
    /// selects the module it concerns. On failure the previous list and
    /// selection stay.
    pub(super) fn settle(
        &self,
        ui: &mut Runtime,
        instrument: &str,
        editor: &InstrumentEditor,
        updated: &ProjectSnapshot,
        focus: Option<NodeId>,
        host: &WidgetId,
    ) -> Result<(), Error> {
        // An edit leaves the selection as it was; only projecting moves it.
        let previous_selection = self.selection.active().get()?;
        let projected = (|| -> Result<(), Error> {
            self.rebuild(ui, instrument, editor, updated, host)?;
            self.selection
                .set_active(focus.map(crate::views::graph::selection_key))?;
            Ok(())
        })();
        if let Err(error) = projected {
            // A structural edit has just committed. Reconciliation keeps the old
            // list on failure. Restore that revision's content and browser.
            crate::song::restore(&mut editor.song.borrow_mut(), updated.revision())?;
            self.browser
                .set(pert_ui::ListSource::new(editor.modules.borrow().clone()))?;
            self.selection.set_active(previous_selection)?;
            return Err(error);
        }
        Ok(())
    }
}
