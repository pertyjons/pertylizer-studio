//! Builds every instrument's canvas and settings.
use super::*;
use crate::components::status::Message;
use perty_project::document::{InstrumentInstance, ProjectCandidate};

/// What every canvas shares.
#[derive(Clone, Copy)]
pub(super) struct Shared<'a> {
    pub(super) owner: &'a SongOwner,
    pub(super) navigation: &'a outline::ModuleNavigation,
    pub(super) editing: &'a Signal<Option<canvas::Editing>>,
    pub(super) feedback: &'a Signal<canvas::Feedback>,
    pub(super) action_status: &'a Signal<Message>,
    pub(super) monitor: &'a patch::MonitorCard,
}

/// What the instruments bring to the Patch view, in project order.
#[derive(Default)]
pub(super) struct Mounted {
    pub(super) inventory: Vec<outline::BrowserInstrument>,
    pub(super) canvases: Vec<Element>,
    pub(super) editors: BTreeMap<String, Rc<canvas::InstrumentEditor>>,
}

pub(super) fn mount(
    ui: &mut Runtime,
    shared: Shared<'_>,
    data: &ProjectCandidate,
) -> Result<Mounted, RuntimeError> {
    let mut mounted = Mounted::default();
    for instrument in &data.instruments {
        let (key, editor, canvas) = one(ui, shared, data, instrument)?;
        mounted.inventory.push(outline::BrowserInstrument {
            key: key.clone(),
            name: instrument.name.clone(),
            category: instrument.category,
            modules: editor.modules.clone(),
        });
        mounted.canvases.push(canvas);
        mounted.editors.insert(key, Rc::new(editor));
    }
    Ok(mounted)
}

/// One instrument's key, editor and canvas.
pub(super) fn one(
    ui: &mut Runtime,
    shared: Shared<'_>,
    data: &ProjectCandidate,
    instrument: &InstrumentInstance,
) -> Result<(String, canvas::InstrumentEditor, Element), RuntimeError> {
    let Shared {
        owner,
        navigation,
        editing,
        feedback,
        action_status,
        monitor,
    } = shared;
    let key = Instruments::key(instrument.id);
    let layouts = patch::saved_positions(data, instrument);
    let edit = edit_script((editing, feedback), &navigation.panels, owner, &key);
    let mut canvas = patch::instrument(
        ui,
        owner.clone(),
        instrument,
        &layouts,
        patch::Surroundings {
            navigation,
            monitor,
            edit: Some(edit.clone()),
            origin: crate::views::graph::Origin::of(&layouts),
        },
    )
    .map_err(pert_ui::ApplicationError::from)?;
    let actions = ui.signal(None);
    canvas.view_actions(actions.clone());
    let settings =
        crate::app::inspector::instrument::Settings::new(ui, owner, action_status, instrument)
            .map_err(pert_ui::ApplicationError::from)?;
    let editor = canvas::InstrumentEditor {
        song: owner.clone(),
        id: instrument.id,
        settings,
        modules: Rc::new(std::cell::RefCell::new(canvas.modules())),
        entries: canvas::entries(instrument).into(),
        memory: canvas.session(),
        actions,
        edit,
    };
    let slot = Slot::element(&key, Some(Element::new(key.clone(), canvas)));
    Ok((key, editor, slot))
}

/// Shows one of the instrument's Scripts in the Script editor, unless it has text of another
/// that is not applied.
fn edit_script(
    (editing, feedback): (&Signal<Option<canvas::Editing>>, &Signal<canvas::Feedback>),
    panels: &pert_ui::ToolWindowController,
    song: &SongOwner,
    instrument: &str,
) -> crate::views::module::EditScript {
    let (editing, panels, key) = (editing.clone(), panels.clone(), instrument.to_owned());
    let (feedback, song) = (feedback.clone(), song.clone());
    std::rc::Rc::new(move |node| {
        // The Script already shown keeps its draft.
        let current = editing.get()?;
        if current
            .as_ref()
            .is_none_or(|shown| shown.instrument != key || shown.node != node)
        {
            if let Some(shown) = &current
                && song.borrow().script_unapplied(shown.node)?
            {
                let text = "Apply or revert this text before you open another Script.";
                feedback.set(Some((shown.clone(), text.to_owned())))?;
                return panels.expand("script").map(|_| ());
            }
            editing.set(Some(canvas::Editing {
                instrument: key.clone(),
                node,
                generation: current.map_or(0, |shown| shown.generation + 1),
            }))?;
        }
        panels.expand("script").map(|_| ())
    })
}
