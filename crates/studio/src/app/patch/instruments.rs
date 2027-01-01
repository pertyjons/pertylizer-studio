//! Builds every instrument's canvas and settings.
use super::*;
use crate::components::status::Message;
use perty_project::document::ProjectCandidate;

/// What the instruments bring to the Patch view, in project order.
#[derive(Default)]
pub(super) struct Mounted {
    pub(super) inventory: Vec<outline::BrowserInstrument>,
    pub(super) canvases: Vec<Element>,
    pub(super) editors: BTreeMap<String, canvas::InstrumentEditor>,
}

pub(super) fn mount(
    ui: &mut Runtime,
    owner: &SongOwner,
    data: &ProjectCandidate,
    navigation: &outline::ModuleNavigation,
    editing: &Signal<Option<canvas::Editing>>,
    action_status: &Signal<Message>,
    monitor: &patch::MonitorCard,
) -> Result<Mounted, RuntimeError> {
    let mut mounted = Mounted::default();
    for instrument in &data.instruments {
        let key = Instruments::key(instrument.id);
        let layouts = crate::views::patch::saved_positions(data, instrument);
        let edit = edit_script(editing, &navigation.panels, &key);
        let mut canvas = patch::instrument(
            ui,
            owner.clone(),
            instrument,
            &layouts,
            crate::views::patch::Surroundings {
                navigation,
                monitor,
                edit: Some(edit.clone()),
                origin: crate::views::graph::Origin::of(&layouts),
            },
        )
        .map_err(pert_ui::ApplicationError::from)?;
        let actions = ui.signal(None);
        canvas.view_actions(actions.clone());
        let modules = Rc::new(std::cell::RefCell::new(canvas.modules()));
        mounted.editors.insert(
            key.clone(),
            canvas::InstrumentEditor {
                song: owner.clone(),
                id: instrument.id,
                settings: crate::app::inspector::instrument::Settings::new(
                    ui,
                    owner,
                    action_status,
                    instrument,
                )
                .map_err(pert_ui::ApplicationError::from)?,
                modules: modules.clone(),
                entries: canvas::entries(instrument).into(),
                memory: canvas.session(),
                actions,
                edit,
            },
        );
        mounted.inventory.push(outline::BrowserInstrument {
            key: key.clone(),
            name: instrument.name.clone(),
            category: instrument.category,
            modules,
        });
        mounted.canvases.push(
            pert_ui::Container::new(Element::new(key.clone(), canvas)).key(format!("slot-{key}")),
        );
    }
    Ok(mounted)
}

/// Shows one of the instrument's Scripts in the Script editor.
fn edit_script(
    editing: &Signal<Option<canvas::Editing>>,
    panels: &pert_ui::ToolWindowController,
    instrument: &str,
) -> crate::views::module::EditScript {
    let (editing, panels, key) = (editing.clone(), panels.clone(), instrument.to_owned());
    std::rc::Rc::new(move |node| {
        // The Script already shown keeps its draft.
        let current = editing.get()?;
        if current
            .as_ref()
            .is_none_or(|shown| shown.instrument != key || shown.node != node)
        {
            editing.set(Some(canvas::Editing {
                instrument: key.clone(),
                node,
                generation: current.map_or(0, |shown| shown.generation + 1),
            }))?;
        }
        panels.expand("script").map(|_| ())
    })
}
