//! Structural edits are followed by a fresh projection of the selected instrument.
mod edit;
mod follow;
mod script;
mod view;
use crate::app::*;
use crate::components::status::Message;
use crate::views::patch;
use crate::{
    document::Error,
    song::Song,
    views::{graph::CanvasMemory, module::script_editor},
};
pub(in crate::app) use follow::refresh_parameters;
use pert_ui::{ListSelection, MenuItem, TreeController, TreeSource};
use pert_ui::{
    PickChoice, PickItem, PickMatcher, PickPending, QuickPick, QuickPickController,
    ToolWindowController,
};
use perty_project::{
    authoring::{operations::AtomicEdit, revision::ProjectSnapshot},
    authoring::{
        operations::{
            EditorEdit, GraphEdit, GraphTarget, InstrumentGraph, NodeDraft, NodeTarget,
            OperationPosition, ProjectOperation,
        },
        presentation,
    },
    document::{InstrumentInstance, ProjectCandidate},
    graph::NodeDefinition,
    identity::{InstrumentId, NodeId},
    mod_matrix::ControlScriptNode,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub(in crate::app) struct InstrumentEditor {
    pub actions: Signal<Option<crate::views::graph::CanvasAction>>,
    pub song: Rc<RefCell<Song>>,
    pub id: InstrumentId,
    pub settings: crate::app::inspector::instrument::Settings,
    pub modules: Rc<RefCell<crate::views::outline::Modules>>,
    /// What the cards were built for.
    pub entries: RefCell<Entries>,
    pub memory: CanvasMemory<perty_project::authoring::operations::GraphConnection>,
    /// Opens one of the instrument's Scripts in the Script editor.
    pub edit: crate::views::module::EditScript,
}

/// The instrument tree, which follows names and categories.
pub(in crate::app) struct Roster {
    pub context: crate::app::context::Instruments,
    pub tree: TreeController,
    pub items: Rc<RefCell<Vec<crate::views::outline::BrowserInstrument>>>,
    pub shown: RefCell<crate::views::outline::Outline>,
}

pub(in crate::app) type MapChoices = Rc<[(perty_project::identity::SampleMapId, String)]>;

pub(crate) struct Palette {
    pub(in crate::app) song: SongOwner,
    pub(in crate::app) grids: Rc<crate::app::grids::Editors>,
    pub(in crate::app) monitor: patch::MonitorCard,
    pub(in crate::app) icons: Rc<crate::icons::Icons>,
    pub navigation: crate::views::outline::ModuleNavigation,
    pub(in crate::app) roster: Roster,
    pub(in crate::app) action_status: Signal<Message>,
    pub(in crate::app) maps: Signal<MapChoices>,
    /// One for every instrument that the project has had since it was opened.
    pub(in crate::app) instruments: RefCell<BTreeMap<String, Rc<InstrumentEditor>>>,
    pub root: Rc<RefCell<Option<WidgetId>>>,
    pub active: ReadSignal<Option<String>>,
    pub selection: ListSelection,
    pub browser: Signal<pert_ui::ListSource>,
    pub panels: ToolWindowController,
    pub(in crate::app) editing: Signal<Option<Editing>>,
    pub(in crate::app) feedback: Signal<Feedback>,
    /// Rebuilds the canvases whose cards were built for other entries than the project has.
    pub(in crate::app) refresh: pert_ui::Mailbox<()>,
    pub(in crate::app) queued: Rc<std::cell::Cell<bool>>,
}

/// The entries that edits add to and remove from lists: the rows of each Mod Matrix, with
/// their Scripts, and the segments that each MSEG plays. With them, what the output hears
/// through those rows. Cards and their menus are built for both.
type Entries = (
    Vec<(NodeId, Vec<(usize, Option<NodeId>)>)>,
    perty_render::owned_patch::Audible,
);

pub(in crate::app) fn entries(instrument: &InstrumentInstance) -> Entries {
    let nodes = [&instrument.patch.graph, &instrument.channel.inserts];
    let lists = (nodes.into_iter().flat_map(|graph| &graph.nodes))
        .filter_map(|node| {
            let entries = match &node.definition {
                NodeDefinition::ModMatrix(matrix) => (matrix.slots().iter())
                    .map(|slot| {
                        let script = slot.script.as_ref().map(ControlScriptNode::id);
                        (slot.position.index(), script)
                    })
                    .collect(),
                NodeDefinition::Mseg(mseg) => vec![(mseg.active_count().as_u8().into(), None)],
                _ => return None,
            };
            Some((node.id, entries))
        })
        .collect();
    let audible = perty_render::owned_patch::Audible::new(&instrument.patch.graph);
    (lists, audible)
}

impl Palette {
    pub(in crate::app) fn editor(&self, instrument: &str) -> Option<Rc<InstrumentEditor>> {
        self.instruments.borrow().get(instrument).cloned()
    }
}

/// The Script the Script editor shows. Each reload from the document counts
/// a new generation, so the editor reads the Script again.
#[derive(Clone, PartialEq)]
pub(crate) struct Editing {
    pub instrument: String,
    pub node: NodeId,
    pub generation: u64,
}

impl Editing {
    /// Whether both name the same Script, whatever their generation.
    fn same_script(&self, other: &Self) -> bool {
        self.instrument == other.instrument && self.node == other.node
    }
}

/// Apply's outcome, with the Script it was for.
pub(super) type Feedback = Option<(Editing, String)>;

pub(in crate::app) mod creation;

pub(in crate::app) fn map_choices(data: &ProjectCandidate) -> MapChoices {
    data.sampling
        .maps()
        .iter()
        .map(|map| (map.id(), map.name().to_owned()))
        .collect()
}

fn catalogue(maps: &[(perty_project::identity::SampleMapId, String)]) -> Vec<PickItem> {
    let mut items = Vec::new();
    for module in presentation::modules() {
        let Some(graph) = module.instrument_graph else {
            continue;
        };
        let mut item = PickItem::new(module.variant, module.name)
            .detail(module.description)
            .kind(module.category.name());
        if module.category == presentation::Category::Analysis {
            let placement = match graph {
                InstrumentGraph::Patch => "Voice patch",
                InstrumentGraph::Channel => "End of channel insert chain",
            };
            item = item.detail(format!("{placement} · {}", module.description));
        }
        if module.variant != "sampler" {
            items.push(item);
        } else if maps.is_empty() {
            items.push(
                PickItem::new(module.variant, "Sampler (requires a sample map)")
                    .detail("This project has no sample maps")
                    .kind(module.category.name())
                    .disabled(true),
            );
        } else {
            for (id, name) in maps {
                items.push(
                    PickItem::new(
                        format!("sampler/{}", id.as_u64()),
                        format!("Sampler · {name}"),
                    )
                    .detail(module.description)
                    .kind(module.category.name()),
                );
            }
        }
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}
