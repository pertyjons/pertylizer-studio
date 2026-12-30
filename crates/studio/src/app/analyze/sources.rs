//! The signals that Analyze can listen to, as one tree.
use super::*;
use crate::components::panels;
use crate::components::status::Message;
use pert_ui::{
    ColorRole, IconGlyph, ListSelection, RichText, RowItem, SelectionMode, Tooltip, Tree,
    TreeController, TreeItems, TreeSource, component::*,
};
use perty_project::{
    authoring::revision::ProjectSnapshot,
    identity::{ChannelId, InstrumentId, NodeId},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// One signal of the running or last playback.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) target: ObservationTarget,
    /// What it is called on its own, such as in the status.
    pub(super) name: String,
    /// What it is called in its place in the tree.
    pub(super) label: String,
    /// The instrument or monitor that a voice belongs to.
    pub(super) owner: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    Instruments,
    Returns,
    Signals,
    Monitors,
}

impl Group {
    const ALL: [Self; 4] = [
        Self::Instruments,
        Self::Returns,
        Self::Signals,
        Self::Monitors,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Instruments => "Instruments",
            Self::Returns => "Returns",
            Self::Signals => "Mod Grid signals",
            Self::Monitors => "Monitors",
        }
    }

    fn key(self) -> String {
        format!("group-{}", self.name())
    }
}

struct Row {
    /// None at the top.
    parent: Option<String>,
    key: String,
    label: String,
    help: String,
    icon: Option<IconGlyph>,
    target: Option<ObservationTarget>,
}

/// A parent stands before its children.
#[derive(Clone, Default)]
struct Rows(Rc<Vec<Row>>);

impl Rows {
    fn find(&self, key: &str) -> Option<&Row> {
        self.0.iter().find(|row| row.key == key)
    }

    fn under(&self, parent: Option<&str>) -> Vec<String> {
        let rows = self.0.iter().filter(|row| row.parent.as_deref() == parent);
        rows.map(|row| row.key.clone()).collect()
    }
}

impl TreeItems for Rows {
    fn roots(&self) -> Vec<String> {
        self.under(None)
    }

    fn children(&self, key: &str) -> Vec<String> {
        self.under(Some(key))
    }

    fn build(&self, key: &str) -> Option<RowItem> {
        let row = self.find(key)?;
        let mut text = RichText::from(row.label.clone());
        if let Some(icon) = &row.icon {
            text = text.leading_icon(icon.clone());
        }
        let label = Label::new(text)
            .overflow(pert_ui::TextOverflow::Ellipsis)
            .key("label");
        Some(if row.help.is_empty() {
            label.into()
        } else {
            Tooltip::new(label, row.help.clone()).into()
        })
    }

    fn text(&self, key: &str) -> Option<String> {
        Some(self.find(key)?.label.clone())
    }
}

/// The tree stays the same from one playback to the next, so that what is unfolded
/// stays unfolded.
#[derive(Clone)]
pub(super) struct Sources(Rc<State>);

struct State {
    tree: TreeController,
    icons: RefCell<Option<Rc<crate::icons::Icons>>>,
    channels: RefCell<Vec<(ChannelId, InstrumentId)>>,
    /// The row and name of the Mod Grid that each module is in.
    grids: RefCell<BTreeMap<NodeId, (String, String)>>,
    given: RefCell<Arc<[Source]>>,
    /// The key of the source that is listened to.
    listening: RefCell<Option<String>>,
    /// The last one that was selected in the tree. A source can be chosen before playback
    /// gives it a row.
    revealed: RefCell<Option<String>>,
    rows: RefCell<Rows>,
}

impl Sources {
    pub(super) fn new(ui: &Runtime) -> Result<Self, RuntimeError> {
        let selection = ListSelection::new(ui, SelectionMode::Single);
        let tree = TreeController::new(ui, selection, TreeSource::new(Rows::default()))?;
        for group in Group::ALL {
            tree.set_expanded(&group.key(), true)?;
        }
        Ok(Self(Rc::new(State {
            tree,
            icons: RefCell::default(),
            channels: RefCell::default(),
            grids: RefCell::default(),
            given: RefCell::default(),
            listening: RefCell::default(),
            revealed: RefCell::default(),
            rows: RefCell::default(),
        })))
    }

    /// Learns which channel belongs to which instrument, and what is in each Mod Grid.
    pub(super) fn follow(&self, snapshot: &ProjectSnapshot) {
        let data = snapshot.document().data();
        let channels = data.instruments.iter().map(|i| (i.channel.id, i.id));
        self.0.channels.replace(channels.collect());
        let grids = data.mod_grids.iter().flat_map(|grid| {
            let grid = grid.data();
            let inside = (format!("grid-{}", grid.id.as_u64()), grid.name.clone());
            (grid.nodes.iter()).map(move |node| (node.id, inside.clone()))
        });
        self.0.grids.replace(grids.collect());
    }

    /// The row that a source is under, as its key and name, and its label there.
    fn owner(&self, source: &Source) -> (Option<(String, String)>, String) {
        let label = source.label.clone();
        let key = match &source.target {
            ObservationTarget::InstrumentVoiceOutput { instrument, .. } => {
                Some(instrument_key(*instrument))
            }
            ObservationTarget::ModGridSignal { node, .. } => {
                let grids = self.0.grids.borrow();
                // A renamed grid keeps its old name until the next playback.
                let inside = grids.get(node).and_then(|(key, grid)| {
                    let label = label.strip_prefix(grid.as_str())?.strip_prefix(" · ")?;
                    Some(((key.clone(), grid.clone()), label.to_owned()))
                });
                return match inside {
                    Some((grid, label)) => (Some(grid), label),
                    None => (None, label),
                };
            }
            _ => source.owner.as_ref().map(|name| format!("owner-{name}")),
        };
        (key.zip(source.owner.clone()), label)
    }

    /// Shows what can be listened to and marks what is.
    pub(super) fn show(&self, view: &View) -> Result<(), RuntimeError> {
        let listening = view.listening.as_ref().map(|target| self.key(target));
        if *self.0.listening.borrow() == listening
            && Arc::ptr_eq(&self.0.given.borrow(), &view.sources)
        {
            return Ok(());
        }
        self.0.given.replace(view.sources.clone());
        self.0.listening.replace(listening);
        self.rebuild()?;
        self.reveal()
    }

    fn rebuild(&self) -> Result<(), RuntimeError> {
        let rows = Rows(Rc::new(self.rows(&self.0.given.borrow())));
        self.0.rows.replace(rows.clone());
        self.0.tree.set_source(TreeSource::new(rows))?;
        let marked = self.0.listening.borrow().clone();
        self.0
            .tree
            .set_row_markers(marked.map(|key| (key, ColorRole::Primary)))
    }

    /// Selects a new source that is listened to and unfolds what it is in.
    fn reveal(&self) -> Result<(), RuntimeError> {
        let rows = self.0.rows.borrow().clone();
        let listening = self.0.listening.borrow().clone();
        if *self.0.revealed.borrow() == listening {
            return Ok(());
        }
        let Some(row) = listening.as_deref().and_then(|key| rows.find(key)) else {
            return Ok(());
        };
        let mut parent = row.parent.clone();
        while let Some(above) = parent {
            self.0.tree.set_expanded(&above, true)?;
            parent = rows.find(&above).and_then(|row| row.parent.clone());
        }
        self.0.revealed.replace(listening.clone());
        self.0.tree.selection().set_active(listening)
    }

    /// An instrument and its channel are one row.
    fn key(&self, target: &ObservationTarget) -> String {
        if let ObservationTarget::InstrumentChannel { channel } = target
            && let Some((_, id)) = (self.0.channels.borrow().iter()).find(|(c, _)| c == channel)
        {
            return instrument_key(*id);
        }
        format!("tap-{target:?}")
    }

    fn rows(&self, sources: &[Source]) -> Vec<Row> {
        let icons = self.0.icons.borrow();
        let listening = self.0.listening.borrow();
        let icon = |key: &str, choose: fn(&crate::icons::Icons) -> &IconGlyph| {
            let icons = icons.as_deref()?;
            Some(if listening.as_deref() == Some(key) {
                icons.headphones.clone()
            } else {
                choose(icons).clone()
            })
        };
        let mut top = Vec::new();
        let mut groups: BTreeMap<Group, Vec<Row>> = Default::default();
        for source in sources {
            let key = self.key(&source.target);
            let (group, choose): (_, fn(&crate::icons::Icons) -> &IconGlyph) = match source.target {
                ObservationTarget::MasterBus { .. } => (None, |i| &i.master_track),
                ObservationTarget::ReturnBus { .. } => (Some(Group::Returns), |i| &i.mixer_tap),
                ObservationTarget::InstrumentChannel { .. } => {
                    (Some(Group::Instruments), |i| &i.synth_module)
                }
                ObservationTarget::InstrumentVoiceOutput { .. } => {
                    (Some(Group::Instruments), |i| &i.signal_source)
                }
                ObservationTarget::ModGridSignal { .. } => {
                    (Some(Group::Signals), |i| &i.signal_source)
                }
                _ => (Some(Group::Monitors), |i| &i.signal_source),
            };
            let rows = group.map_or(&mut top, |group| groups.entry(group).or_default());
            let (owner, label) = self.owner(source);
            let owner = owner.map(|(owner, name)| {
                // The channel of an instrument is listed before its voices.
                if !rows.iter().any(|row| row.key == owner) {
                    rows.push(Row {
                        parent: group.map(Group::key),
                        icon: icon(
                            &owner,
                            if is_control(&source.target) {
                                |i| &i.mod_graph
                            } else {
                                |i| &i.synth_module
                            },
                        ),
                        key: owner.clone(),
                        label: name,
                        help: String::new(),
                        target: None,
                    });
                }
                owner
            });
            rows.push(Row {
                parent: owner.or_else(|| group.map(Group::key)),
                icon: icon(&key, choose),
                key,
                label,
                help: if is_probe(&source.target) || is_control(&source.target) {
                    format!("Analyze {}", source.name)
                } else {
                    format!("Analyze {} after its fader", source.name)
                },
                target: Some(source.target.clone()),
            });
        }
        for (group, rows) in groups {
            top.push(Row {
                parent: None,
                key: group.key(),
                label: group.name().into(),
                help: String::new(),
                icon: None,
                target: None,
            });
            top.extend(rows);
        }
        top
    }
}

fn instrument_key(instrument: InstrumentId) -> String {
    format!("instrument-{}", instrument.as_u64())
}

impl Editor {
    /// The tree of sources, or what to do to get any.
    pub(super) fn source_tree(
        &self,
        frame: &ReadSignal<Frame>,
        icons: &Rc<crate::icons::Icons>,
    ) -> Result<Element, RuntimeError> {
        self.sources.0.icons.replace(Some(icons.clone()));
        self.sources.rebuild()?;
        let sources = self.sources.clone();
        let pick = self.picker();
        let notice = self.message.clone();
        let listen = move |key: &str| {
            let rows = sources.0.rows.borrow().clone();
            let Some(target) = rows.find(key).and_then(|row| row.target.clone()) else {
                return Ok(());
            };
            notice.set(if pick(target)? {
                Message::default()
            } else {
                Message::error("Cannot switch source")
            })
        };
        let tree = self.sources.0.tree.clone();
        let empty = frame.map(|f| f.0.sources.is_empty())?;
        Ok(Dynamic::new(empty, move |_, empty| {
            if *empty {
                return panels::form(vec![Label::new("Play a key or start playback").key("idle")]);
            }
            match Tree::new(&tree, MetricRole::ControlHeight) {
                Ok(shown) => {
                    let (press, enter) = (listen.clone(), listen.clone());
                    shown
                        .on_row_press(move |_, key| press(key))
                        .on_activate(move |_, key| enter(key))
                        .key("source-tree")
                }
                Err(e) => Label::new(e.to_string()).key("error"),
            }
        })
        .key("source-list"))
    }
}

#[cfg(test)]
mod tests;
