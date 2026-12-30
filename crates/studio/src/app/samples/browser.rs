//! Project IDs own list selection independently of row order or duplicate names.
use super::*;
use crate::components::status::Message;
pub(super) mod catalog;
use crate::components::panels;
use catalog::{Entry, Order};
use pert_ui::{
    ChangeOrigin, ListItems, ListSelection, ListSource, RowItem, SelectionMode, Tab, Tabs,
    VirtualList,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Sample(SampleId),
    Map(SampleMapId),
}
impl Item {
    fn key(self) -> String {
        match self {
            Self::Sample(id) => format!("sample-{}", id.as_u64()),
            Self::Map(id) => format!("map-{}", id.as_u64()),
        }
    }
}
struct Rows {
    entries: Vec<Entry>,
    icon: pert_ui::IconGlyph,
}
impl ListItems for Rows {
    fn len(&self) -> usize {
        self.entries.len()
    }
    fn key(&self, index: usize) -> Option<String> {
        Some(self.entries.get(index)?.item.key())
    }
    fn semantic_item(&self, index: usize) -> Option<pert_ui::SemanticItem> {
        Some(
            pert_ui::SemanticItem::new(self.entries.get(index)?.name.clone())
                .action(pert_ui::SemanticAction::Activate),
        )
    }
    fn build(&self, index: usize) -> Option<RowItem> {
        let entry = self.entries.get(index)?;
        Some(
            pert_ui::Container::new(
                Label::new(entry.name.clone())
                    .leading_icon(self.icon.clone())
                    .overflow(pert_ui::TextOverflow::Ellipsis)
                    .key("name"),
            )
            .padding(panels::INSET)
            .key("row")
            .into(),
        )
    }
}

/// A list outlives the rows it shows, so its source is updated in place.
struct Entries {
    selection: ListSelection,
    entries: Signal<Vec<Entry>>,
    query: Signal<String>,
    order: Signal<Order>,
}
impl Entries {
    fn new(ui: &Runtime) -> Self {
        Self {
            selection: ListSelection::new(ui, SelectionMode::Single),
            entries: ui.signal(Vec::new()),
            query: ui.signal(String::new()),
            order: ui.signal(Order::Project),
        }
    }
}

pub(super) struct Browsers {
    samples: Entries,
    maps: Entries,
    panels: pert_ui::ToolWindowController,
}
impl Browsers {
    pub(super) fn new(ui: &Runtime) -> Self {
        Self {
            samples: Entries::new(ui),
            maps: Entries::new(ui),
            panels: pert_ui::ToolWindowController::new(),
        }
    }
}
impl Editor {
    pub(super) fn navigate(
        self: &Rc<Self>,
        cx: &mut EventContext,
        next: Selection,
    ) -> Result<(), RuntimeError> {
        let weak = Rc::downgrade(self);
        cx.defer(move |ui| {
            weak.upgrade()
                .map_or(Ok(()), |editor| editor.go_to(ui, next))
        })?;
        Ok(())
    }

    /// Opens a map in the map editor.
    pub(in crate::app) fn show_map(
        self: &Rc<Self>,
        ui: &mut Runtime,
        id: SampleMapId,
    ) -> Result<(), RuntimeError> {
        let next = Selection {
            mapping: true,
            sample: self.selection.get().sample,
            map: Some(id),
            zone: None,
            empty_hit: false,
        };
        self.go_to(ui, next)
    }

    fn go_to(self: &Rc<Self>, ui: &mut Runtime, next: Selection) -> Result<(), RuntimeError> {
        if self.selection.get() != next {
            if let Err(err) = self.check_draft() {
                self.status.set(Message::error(err))?;
                // Tabs retain a user selection through reconciliation. Reveal
                // the still-mounted plot explicitly when navigation is refused.
                self.refresh(ui).map_err(app_error)?;
                if let Some(root) = self.nav.root.borrow().as_ref()
                    && let Some(plot) = ui.find_descendant(root, "zone-map")?
                    && !ui.reveal(&plot)?.is_revealed()
                {
                    self.status
                        .set("Return to Sample Map Editor to apply or revert the zone".into())?;
                }
                return Ok(());
            }
            self.selection.set(next);
            self.status.set(Message::default())?;
            self.refresh(ui).map_err(app_error)?;
        }
        Ok(())
    }

    fn list(
        self: &Rc<Self>,
        ui: &Runtime,
        rows: Rows,
        prefix: &'static str,
        list: &Entries,
        current: Option<Item>,
    ) -> Result<Element, Error> {
        let active = current.map(Item::key);
        list.entries.set(rows.entries)?;
        let source = ReadSignal::combine(
            (&list.entries, &list.query, &list.order),
            move |(entries, query, order)| {
                ListSource::new(Rows {
                    entries: Rows::filtered(entries, query, *order),
                    icon: rows.icon.clone(),
                })
            },
        )?;
        if list.selection.active().get()? != active {
            list.selection.set_active(active)?;
        }
        let weak = Rc::downgrade(self);
        let choose = move |cx: &mut EventContext, key: &str| {
            let Some(editor) = weak.upgrade() else {
                return Ok(());
            };
            let snapshot = editor.owner.borrow().core.snapshot();
            let data = &snapshot.document().data().sampling;
            let samples = data.samples().iter().map(|s| Item::Sample(s.id()));
            let maps = data.maps().iter().map(|m| Item::Map(m.id()));
            let Some(item) = samples.chain(maps).find(|item| item.key() == key) else {
                return Ok(());
            };
            let mut next = editor.selection.get();
            match item {
                Item::Sample(id) => {
                    if next.sample != Some(id) {
                        let maps = data.maps();
                        let uses = |m: &&SampleMap| m.zones().iter().any(|z| z.sample() == id);
                        if let Some(map) = maps
                            .iter()
                            .filter(uses)
                            .find(|m| Some(m.id()) == next.map)
                            .or_else(|| maps.iter().find(uses))
                        {
                            next.map = Some(map.id());
                            next.zone = None;
                            next.empty_hit = false;
                        }
                    }
                    next.sample = Some(id);
                    next.mapping = false;
                }
                Item::Map(id) => {
                    if next.map != Some(id) {
                        next.zone = None;
                        next.empty_hit = false;
                    }
                    next.map = Some(id);
                    next.mapping = true;
                }
            }
            editor.navigate(cx, next)
        };
        let press = choose.clone();
        let activate = choose.clone();
        let body = VirtualList::new(source, MetricRole::ControlHeight)?
            .report_items(pert_ui::SemanticRole::ListBox)
            .selection(list.selection.clone())
            .on_row_press(move |cx, key| press(cx, key))
            .on_activate(move |cx, key| activate(cx, key))
            .on_selection_change(move |cx, change| {
                if change.origin == ChangeOrigin::User
                    && let Some(key) = change.active.as_deref()
                {
                    choose(cx, key)?;
                }
                Ok(())
            })
            .key(format!("{prefix}-list"));
        let header = list.controls(ui, prefix)?;
        Ok(RegionLayout::new()
            .fixed()
            .top(header)
            .center(body)
            .key(format!("{prefix}-browser")))
    }

    fn tabs(self: &Rc<Self>, state: Selection, plot: Element) -> Element {
        let weak = Rc::downgrade(self);
        let empty = Label::new("").key("inactive");
        let (wave, map, active) = if state.mapping {
            (empty, plot, "map")
        } else {
            (plot, empty, "wave")
        };
        Tabs::new([
            Tab::new("wave", "Waveform", wave)
                .leading_icon(self.nav.icons.waveform_time.clone())
                .fixed(),
            Tab::new("map", "Sample Map Editor", map)
                .leading_icon(self.nav.icons.sample_map.clone())
                .fixed(),
        ])
        .selected(active)
        .on_select(move |cx, change| {
            if change.origin == ChangeOrigin::User
                && let Some(editor) = weak.upgrade()
                && let Some(key) = change.selected.as_deref()
            {
                editor.navigate(
                    cx,
                    Selection {
                        mapping: key == "map",
                        ..editor.selection.get()
                    },
                )?;
            }
            Ok(())
        })
        .key(format!("sample-tabs-{active}"))
    }

    pub(super) fn import_tool(&self) -> Element {
        let controller = self.browsers.panels.clone();
        let help = "Open the Import panel to add a WAV file or a test tone";
        toolbar::primary("import", Icon::Add, "Import", help, move |_| {
            controller.expand("sample-import").map(|_| ())
        })
    }

    pub(super) fn layout(
        self: &Rc<Self>,
        ui: &Runtime,
        snap: &ProjectSnapshot,
        plot: Element,
        properties: Vec<Element>,
    ) -> Result<Element, Error> {
        let state = self.selection.get();
        let icons = &self.nav.icons;
        let data = &snap.document().data().sampling;
        let samples = self.list(
            ui,
            Rows {
                entries: catalog::samples(snap)?,
                icon: icons.sampler.clone(),
            },
            "sample",
            &self.browsers.samples,
            state.sample.map(Item::Sample),
        )?;
        let maps = self.list(
            ui,
            Rows {
                entries: data.maps().iter().map(Entry::map).collect(),
                icon: icons.sample_map.clone(),
            },
            "map",
            &self.browsers.maps,
            state.map.map(Item::Map),
        )?;
        let panel = |key: &str, items| ScrollArea::new(panels::form(items)).key(key.to_owned());
        let layout = panels::editor(self.tabs(state, plot), &self.browsers.panels, icons)
            .detachable(true)
            .window(
                panels::browser("sample-library", "Samples", samples, icons.sampler.clone())
                    .actions(self.removal(state, false))
                    .expanded(true),
            )
            .window(
                panels::browser("sample-maps", "Sample Maps", maps, icons.sample_map.clone())
                    .actions(self.removal(state, true))
                    .group(pert_ui::StripeGroup::End)
                    .expanded(true),
            );
        let layout = if state.mapping {
            layout.window(
                ToolWindow::new("sample-inspector", "Inspector", panel("fields", properties))
                    .edge(ToolEdge::Right)
                    .icon(icons.inspector.clone())
                    .extent(280.into())
                    .expanded(true),
            )
        } else {
            layout
        };
        Ok(layout
            .window(
                ToolWindow::new(
                    "sample-import",
                    "Import",
                    panel("import-controls", self.import_controls(ui)),
                )
                .edge(ToolEdge::Right)
                .icon(icons.sample_import.clone())
                .extent(280.into())
                .expanded(data.samples().is_empty()),
            )
            .key("sample-panels"))
    }
}
