//! Retained rows for the Studio instrument and module browsers.
use crate::components::status::Message;
use pert_ui::{Label, RowItem, TextSource, TreeItems, component::*, prelude::*};

use perty_project::identity::{EdgeId, NodeId};

/// Navigation requests are independent of project edits and card coordinates.
#[derive(Clone)]
pub(crate) struct ModuleNavigation {
    pub icons: std::rc::Rc<crate::icons::Icons>,
    pub selection: pert_ui::ListSelection,
    pub locate: Signal<Option<NodeId>>,
    pub trace: Signal<Option<(NodeId, Vec<EdgeId>)>>,
    pub panels: pert_ui::ToolWindowController,
    /// Opens the Mixer. Only a Mod Grid's targets offer it.
    pub mixer: Option<MixerLink>,
}

/// How a module shows the Mixer strips that it changes.
#[derive(Clone)]
pub(crate) struct MixerLink {
    pub icon: pert_ui::IconGlyph,
    pub show: ShowChannel,
}

type ShowChannel = std::rc::Rc<
    dyn Fn(
        &mut pert_ui::EventContext,
        perty_render::owned_patch::MixChannel,
    ) -> Result<(), RuntimeError>,
>;

impl ModuleNavigation {
    pub(crate) fn browser(
        &self,
        modules: ReadSignal<pert_ui::ListSource>,
    ) -> Result<pert_ui::VirtualList, RuntimeError> {
        let clicked = self.clone();
        let pressed = self.clone();
        // A primary press precedes the settled selection callback. Suppress
        // only its duplicate notification, including after external selection.
        let press = std::rc::Rc::new(std::cell::Cell::new(None));
        let pending = press.clone();
        let activate = self.clone();
        Ok(
            pert_ui::VirtualList::new(modules, MetricRole::ControlHeight)?
                .selection(self.selection.clone())
                .on_row_press(move |_, key| {
                    pressed.activate(key)?;
                    press.set(super::graph::selection_node(key));
                    Ok(())
                })
                .on_selection_change(move |_, change| {
                    let handled = pending.take();
                    if change.origin == pert_ui::ChangeOrigin::User
                        && let Some(key) = &change.active
                        && handled != super::graph::selection_node(key)
                    {
                        clicked.activate(key)?;
                    }
                    Ok(())
                })
                .on_activate(move |_, key| activate.activate(key)),
        )
    }

    pub fn activate(&self, key: &str) -> Result<(), RuntimeError> {
        if let Some(node) = super::graph::selection_node(key) {
            self.trace.set(None)?;
            self.panels.expand("inspector")?;
            self.locate.set(Some(node))?;
        }
        Ok(())
    }

    pub fn follow_cable(&self, node: NodeId, edge: EdgeId) -> Result<(), RuntimeError> {
        self.selection
            .set_active(Some(super::graph::selection_key(node)))?;
        self.trace.set(Some((node, vec![edge])))?;
        self.locate.set(Some(node))
    }
}

/// A card's modulation badge opens its cables in the Inspector.
#[derive(Clone)]
pub(super) struct PortLinks {
    pub edges: Vec<EdgeId>,
    pub from_envelope: bool,
    pub from_modulator: bool,
    pub node: NodeId,
    pub navigation: ModuleNavigation,
}
impl PortLinks {
    pub fn element(&self) -> Element {
        let links = self.clone();
        pert_ui::Link::new(self.edges.len().to_string(), move |_| {
            let navigation = &links.navigation;
            navigation
                .selection
                .set_active(Some(super::graph::selection_key(links.node)))?;
            navigation
                .trace
                .set(Some((links.node, links.edges.clone())))?;
            navigation.panels.expand("inspector")?;
            Ok(())
        })
        .leading_icon(pert_ui::Icon::Link)
        .style(pert_ui::TextStyle::Caption)
        .key("port-links")
    }
}

#[derive(Clone)]
pub(super) enum OutlineContent {
    Text(TextSource),
    Socket {
        label: String,
        status: String,
    },
    Control {
        label: String,
        status: crate::console::EditorStatus,
        build: std::rc::Rc<dyn Fn(RowStyle) -> Element>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowStyle {
    Tree,
    Property,
}

type Entry = (String, String, OutlineContent);

#[derive(Clone, Default)]
pub(crate) struct Outline {
    rows: std::rc::Rc<Vec<Entry>>,
}

#[derive(Clone, Default)]
pub(crate) struct Modules {
    rows: std::rc::Rc<Vec<(String, TextSource, pert_ui::IconGlyph)>>,
    details: std::rc::Rc<Vec<Entry>>,
}

impl pert_ui::ListItems for Modules {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn key(&self, index: usize) -> Option<String> {
        self.rows.get(index).map(|row| row.0.clone())
    }
    fn build(&self, index: usize) -> Option<RowItem> {
        let (_, title, icon) = self.rows.get(index)?;
        let label = Label::new(title.clone())
            .leading_icon(icon.clone())
            .overflow(pert_ui::TextOverflow::Ellipsis)
            .key("label");
        Some(ModuleRow { label: Some(label) }.into())
    }
}

/// Center the label vertically while preserving horizontal text insets.
struct ModuleRow {
    label: Option<Element>,
}

impl Component for ModuleRow {
    fn take_children(&mut self) -> Vec<Element> {
        self.label.take().into_iter().collect()
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn measure(&self, cx: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        cx.measure(0, space)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let inset = 6.0_f32.min(size.width() / 2.);
        let width = size.width() - 2. * inset;
        let label = cx.measure(0, Constraints::new(Some(width), Some(size.height()))?)?;
        let height = label.height().min(size.height());
        cx.place(
            0,
            Rect::new(inset, (size.height() - height) / 2., width, height)?,
        )
    }
}

impl Modules {
    pub(super) fn add(&mut self, key: &str, title: TextSource, icon: pert_ui::IconGlyph) {
        std::rc::Rc::make_mut(&mut self.rows).push((key.to_owned(), title, icon));
    }
    pub fn contains(&self, key: &str) -> bool {
        self.rows.iter().any(|row| row.0 == key)
    }
    pub(super) fn detail(&mut self, parent: &str, key: &str, content: OutlineContent) {
        std::rc::Rc::make_mut(&mut self.details).push((parent.to_owned(), key.to_owned(), content));
    }

    /// Reuse live bindings, but give each editor its own focus and draft.
    pub(crate) fn controls(
        &self,
        parent: &str,
        grid_key: &str,
    ) -> Result<Vec<Element>, RuntimeError> {
        let mut items = Vec::new();
        let mut properties = Vec::new();
        let mut diagnostic = None;
        for (_, key, content) in self.details.iter().filter(|(p, _, _)| p == parent) {
            let key = format!("inspect-{key}");
            match content {
                OutlineContent::Text(text) => items.push(Label::new(text.clone()).key(key)),
                OutlineContent::Socket { label, status, .. } => {
                    properties.push(Property::new(
                        key,
                        label.clone(),
                        Label::new(status.clone()).key("status"),
                    ));
                }
                OutlineContent::Control {
                    label,
                    build,
                    status,
                } => {
                    diagnostic.get_or_insert(status);
                    properties.push(Property::new(key, label.clone(), build(RowStyle::Property)));
                }
            }
        }
        if !properties.is_empty() {
            items.push(PropertyGrid::new(properties).key(grid_key));
        }
        if let Some(status) = diagnostic {
            items.push(field_diagnostic(status)?);
        }
        Ok(items)
    }
}

pub(super) fn field_diagnostic(
    status: &crate::console::EditorStatus,
) -> Result<Element, RuntimeError> {
    let refused = status.map(|text| !text.is_empty())?;
    Ok(
        pert_ui::View::new(Label::new(status.map(Message::to_string)?).key("text"))
            .visible_signal(refused)
            .key("field-diagnostic"),
    )
}

impl Outline {
    pub(super) fn add(&mut self, parent: &str, key: &str, label: impl Into<TextSource>) {
        self.add_content(parent, key, OutlineContent::Text(label.into()));
    }

    pub(super) fn add_content(&mut self, parent: &str, key: &str, content: OutlineContent) {
        std::rc::Rc::make_mut(&mut self.rows).push((parent.to_owned(), key.to_owned(), content));
    }
}

impl TreeItems for Outline {
    fn roots(&self) -> Vec<String> {
        self.children("")
    }

    fn children(&self, key: &str) -> Vec<String> {
        self.rows
            .iter()
            .filter(|(parent, _, _)| parent == key)
            .map(|(_, key, _)| key.clone())
            .collect()
    }

    fn build(&self, key: &str) -> Option<RowItem> {
        let (_, _, label) = self.rows.iter().find(|(_, id, _)| id == key)?;
        Some(label.element().into())
    }
}
impl OutlineContent {
    pub(super) fn element(&self) -> Element {
        match self {
            Self::Control { build, .. } => build(RowStyle::Tree),
            Self::Socket { label, .. } => Label::new(label.clone()).key("label"),
            Self::Text(label) => Label::new(label.clone())
                .overflow(pert_ui::TextOverflow::Ellipsis)
                .key("label"),
        }
    }
}

pub(crate) struct BrowserInstrument {
    pub key: String,
    pub name: String,
    pub category: perty_project::document::InstrumentCategory,
    pub modules: std::rc::Rc<std::cell::RefCell<Modules>>,
}

pub(crate) fn instruments(icons: &crate::icons::Icons, items: &[BrowserInstrument]) -> Outline {
    use perty_project::document::InstrumentCategory::*;
    let mut tree = Outline::default();
    for (category, name) in [
        (Bass, "Bass"),
        (Lead, "Lead"),
        (Pad, "Pad"),
        (Drums, "Drums"),
        (Keys, "Keys"),
        (Arp, "Arp"),
        (Fx, "FX"),
        (Uncategorized, "Uncategorized"),
    ] {
        let group = format!("category-{name}");
        let mut members = items.iter().filter(|i| i.category == category).peekable();
        if members.peek().is_some() {
            tree.add("", &group, name);
            for instrument in members {
                let icon = match category {
                    Bass => &icons.instrument_bass,
                    Lead => &icons.instrument_lead,
                    Pad => &icons.pad_synth,
                    Drums => &icons.instrument_drums,
                    Keys => &icons.piano,
                    Arp => &icons.arpeggiator,
                    Fx => &icons.effects,
                    _ => &icons.synth_module,
                };
                tree.add(
                    &group,
                    &instrument.key,
                    pert_ui::RichText::from(instrument.name.clone()).leading_icon(icon.clone()),
                );
            }
        }
    }
    tree
}
