//! Patch-specific tree, canvas and local tool layout.
mod instruments;
mod toolbar;
mod views;
mod windows;
use toolbar::patch_toolbar;
pub(super) use toolbar::{ADD_INSTRUMENT, add_instrument, remove_instrument};
use views::{InstrumentViews, Slot};
pub(super) mod canvas;
use super::{SongOwner, context::Instruments, workspace::Navigation};
use crate::components::status;
use crate::views::{outline, patch};
use pert_ui::{
    ListSelection, RegionLayout, SelectionMode, ToolEdge, ToolWindow, Tree, TreeController,
    TreeSource, prelude::*,
};
use std::{collections::BTreeMap, rc::Rc};
pub(super) const PATCH_HELP: [&str; 4] = [
    "Right-click the background and choose New to add a module",
    "Drag module titles to move modules",
    "Middle-drag or scroll the wheel to pan",
    "Ctrl/Cmd+wheel to zoom · Home to reset · Esc to cancel",
];

pub(super) struct Patch {
    pub(super) revision: Signal<perty_project::authoring::revision::RevisionOrdinal>,
    pub(super) view: Element,
    pub(super) projection: Rc<canvas::Palette>,
    pub(super) instruments: Instruments,
}

pub(super) fn build(
    ui: &mut Runtime,
    owner: &SongOwner,
    nav: &Navigation,
    monitor: patch::MonitorCard,
) -> Result<Patch, RuntimeError> {
    let song = owner.borrow();
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let selection = ListSelection::new(ui, SelectionMode::Single);
    let instrument_selection = ListSelection::new(ui, SelectionMode::Single);
    let panels = pert_ui::ToolWindowController::new();
    let navigation = outline::ModuleNavigation {
        icons: nav.icons.clone(),
        selection: selection.clone(),
        locate: ui.signal(None),
        trace: ui.signal(None),
        panels: panels.clone(),
        mixer: None,
    };
    // The Script the Script editor shows, by instrument and node.
    let editing = ui.signal(None::<canvas::Editing>);
    let feedback = ui.signal(None);
    let action_status = ui.signal(status::Message::default());

    let default = data
        .instruments
        .iter()
        .find(|i| i.name == "Carpenter Pulse Bass")
        .or_else(|| data.instruments.first())
        .map(|i| i.id);
    let context = Instruments::new(
        ui,
        data.instruments
            .iter()
            .map(|i| (i.id, i.name.clone()))
            .collect(),
        default,
    );
    let default = default.map(Instruments::key);
    let instruments::Mounted {
        inventory,
        canvases,
        editors,
    } = instruments::mount(
        ui,
        instruments::Shared {
            owner,
            navigation: &navigation,
            editing: &editing,
            feedback: &feedback,
            action_status: &action_status,
            monitor: &monitor,
        },
        data,
    )?;
    let patch_modules = modules_of(&inventory, default.as_deref());
    let instrument_tree = outline::instruments(&nav.icons, &inventory);
    let groups = pert_ui::TreeItems::roots(&instrument_tree);
    let instruments = TreeController::new(
        ui,
        instrument_selection.clone(),
        TreeSource::new(instrument_tree.clone()),
    )?;
    for group in groups {
        instruments.set_expanded(&group, true)?;
    }
    instrument_selection.set_active(default.clone())?;
    let modules = ui.signal(patch_modules);
    // A category row in the tree can be selected without closing the instrument.
    let chosen = context.chosen();
    let active = chosen.map(|id| id.map(Instruments::key))?;
    let heading = ReadSignal::combine((&chosen, &context.names()), move |(id, names)| {
        id.and_then(|id| names.get(&id))
            .map_or("No instruments", String::as_str)
            .to_owned()
    })?;
    let queued = Rc::new(std::cell::Cell::new(false));
    let target = Rc::new(std::cell::OnceCell::<std::rc::Weak<canvas::Palette>>::new());
    let refresh = {
        let (target, queued) = (target.clone(), queued.clone());
        ui.mailbox(pert_ui::Capacity::new(1)?, move |ui, ()| {
            queued.set(false);
            if let Some(palette) = target.get().and_then(std::rc::Weak::upgrade) {
                palette
                    .follow_entries(ui)
                    .map_err(crate::document::app_error)?;
            }
            Ok(())
        })?
    };
    let projection = Rc::new(canvas::Palette {
        refresh,
        queued,
        song: owner.clone(),
        grids: nav.grids.clone(),
        monitor,
        icons: nav.icons.clone(),
        navigation: navigation.clone(),
        editing,
        feedback,
        action_status,
        roster: canvas::Roster {
            context: context.clone(),
            tree: instruments,
            items: Rc::new(std::cell::RefCell::new(inventory)),
            shown: std::cell::RefCell::new(instrument_tree),
        },
        maps: ui.signal(canvas::map_choices(data)),
        instruments: std::cell::RefCell::new(editors),
        root: nav.root.clone(),
        active: active.clone(),
        selection,
        browser: modules,
        panels,
    });
    target.get_or_init(|| Rc::downgrade(&projection));
    let palette = projection.clone().element(ui)?;
    let revision = ui.signal(snapshot.revision().ordinal());
    let (inspector, follow) =
        super::inspector::panel(ui, &projection, &context, revision.read_only())?;
    let views = InstrumentViews {
        follow,
        children: canvases,
        active,
        selected: default,
    };
    let editor = windows::editor(&projection, views, inspector)?;
    let header = patch_toolbar(ui, &projection, heading, palette)?;
    let hint = status::fixed(ui, &PATCH_HELP.join(" · "));
    let message = projection.action_status.read_only();
    let patch = RegionLayout::new()
        .fixed()
        .top(header)
        .center(editor.key("editor"))
        .bottom(status::line("cable-status", &message, &hint, nav.places())?);

    Ok(Patch {
        revision,
        view: patch.key("patch-view"),
        projection,
        instruments: context,
    })
}

/// The modules of one instrument, or none.
fn modules_of(inventory: &[outline::BrowserInstrument], key: Option<&str>) -> pert_ui::ListSource {
    inventory
        .iter()
        .find(|item| Some(item.key.as_str()) == key)
        .map(|item| pert_ui::ListSource::new(item.modules.borrow().clone()))
        .unwrap_or_else(|| pert_ui::ListSource::new(outline::Modules::default()))
}
