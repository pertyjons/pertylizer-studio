//! Projects document changes onto the mounted canvas.
use super::*;
use crate::app::{
    context::Instruments,
    patch::{Slot, instruments},
};
use crate::components::status::Message;

impl Palette {
    /// Brings the instruments, their names and settings to the project's values.
    pub(in crate::app) fn follow(&self, snapshot: &ProjectSnapshot) -> Result<(), RuntimeError> {
        let data = snapshot.document().data();
        let instruments = &data.instruments;
        if !self
            .maps
            .get()?
            .iter()
            .map(|(id, name)| (*id, name.as_str()))
            .eq(data.sampling.maps().iter().map(|m| (m.id(), m.name())))
        {
            self.maps.set(map_choices(data))?;
        }
        let context = &self.roster.context;
        let before = context.chosen().get()?;
        context.follow(instruments.iter().map(|i| (i.id, i.name.clone())).collect())?;
        let mut items = Vec::new();
        let mut changed = false;
        // Refresh every editor even if a control fails. Report the first
        // failure to the caller, just as each instrument does for its controls.
        let mut outcome = Ok(());
        for instance in instruments {
            let key = crate::app::context::Instruments::key(instance.id);
            if let Some(editor) = self.editor(&key) {
                outcome = outcome.and(editor.settings.follow(instance));
                changed |= *editor.entries.borrow() != entries(instance);
                items.push(crate::views::outline::BrowserInstrument {
                    key,
                    name: instance.name.clone(),
                    category: instance.category,
                    modules: editor.modules.clone(),
                });
            }
        }
        let row = |item: &crate::views::outline::BrowserInstrument| {
            (item.key.clone(), item.name.clone(), item.category)
        };
        let shown = self.roster.items.replace(items);
        if !shown
            .iter()
            .map(row)
            .eq(self.roster.items.borrow().iter().map(row))
        {
            let outline =
                crate::views::outline::instruments(&self.icons, &self.roster.items.borrow());
            let groups = pert_ui::TreeItems::roots(&outline);
            let present = pert_ui::TreeItems::roots(&*self.roster.shown.borrow());
            self.roster.shown.replace(outline.clone());
            self.roster.tree.set_source(TreeSource::new(outline))?;
            // A category that a move created opens, so its instrument shows.
            for group in groups.iter().filter(|group| !present.contains(group)) {
                self.roster.tree.set_expanded(group, true)?;
            }
        }
        let chosen = context.chosen().get()?;
        if chosen != before {
            let key = chosen.map(crate::app::context::Instruments::key);
            self.roster.tree.selection().set_active(key.clone())?;
            self.show_instrument(key.as_deref())?;
        }
        if changed && !self.queued.replace(true) {
            self.refresh.sender().send(()).map_err(|error| {
                self.queued.set(false);
                crate::document::app_error(format!("{error:?}").into())
            })?;
        }
        outcome
    }

    /// Rebuilds the canvases whose cards have other entries than the project.
    pub(in crate::app) fn follow_entries(&self, ui: &mut Runtime) -> Result<(), Error> {
        let Some(root) = self.root.borrow().clone() else {
            return Ok(());
        };
        let editors = self.instruments.borrow().clone();
        for (key, editor) in &editors {
            let snapshot = editor.song.borrow().core.snapshot();
            let instruments = &snapshot.document().data().instruments;
            let instance = instruments.iter().find(|entry| entry.id == editor.id);
            if instance.is_none_or(|instance| *editor.entries.borrow() == entries(instance)) {
                continue;
            }
            let host = ui
                .find_descendant(&root, &format!("slot-{key}"))?
                .ok_or("Missing canvas")?;
            let focus = focused_path(ui, &host)?;
            self.rebuild(ui, key, editor, &snapshot, &host)?;
            // The Script of a row that an edit removed leaves the Script editor too.
            let shown = self.editing.get()?.filter(|shown| shown.instrument == *key);
            if let (Some(shown), Some(instance)) = (shown, instance)
                && crate::scripting::script::find(instance, shown.node).is_none()
                && editor.song.borrow().script_draft.borrow().is_none()
            {
                self.close_script(&editor.song.borrow())?;
            }
            if let Some(path) = focus {
                restore_focus(ui, &host, &path)?;
            }
        }
        Ok(())
    }

    /// The module that is selected on the open canvas.
    pub(in crate::app) fn module(&self) -> Result<Option<String>, RuntimeError> {
        self.selection.active().get()
    }
    /// Selects a module again after an edit that removed it was taken back.
    pub(in crate::app) fn restore_module(
        &self,
        module: Option<String>,
    ) -> Result<(), RuntimeError> {
        if self.module()? != module {
            self.selection.set_active(module)?;
        }
        Ok(())
    }

    /// Rebuilds changed instruments, including those hidden by another tab.
    pub(in crate::app) fn project_history(
        self: &Rc<Self>,
        ui: &mut Runtime,
        owner: &Rc<RefCell<Song>>,
        old: &ProjectSnapshot,
    ) -> Result<(), Error> {
        self.action_status.set(Message::default())?;
        let new = owner.borrow().core.snapshot();
        let root = self.root.borrow().clone().ok_or("Studio is closed")?;
        // A canvas made now already shows the new project.
        let editors = self.instruments.borrow().clone();
        self.adopt(ui, owner, &new, &root)?;
        for (key, editor) in &editors {
            let instance = |snapshot: &ProjectSnapshot| {
                let data = snapshot.document().data();
                let instance = data.instruments.iter().find(|i| i.id == editor.id)?;
                let saved = crate::views::patch::saved_positions(data, instance);
                Some((instance.clone(), saved))
            };
            let Some((current, positions)) = instance(&new) else {
                if instance(old).is_some() {
                    self.retire(ui, key, editor, &root, old)?;
                }
                continue;
            };
            let (graphs, moved) = match instance(old) {
                Some((prior, saved)) => (
                    prior.patch.graph != current.patch.graph
                        || prior.channel.inserts != current.channel.inserts,
                    editor.memory.follow(&saved, &positions)?,
                ),
                None => (true, false),
            };
            if !graphs && !moved {
                continue;
            }
            let host = ui
                .find_descendant(&root, &format!("slot-{key}"))?
                .ok_or("Missing canvas")?;
            self.rebuild(ui, key, editor, &new, &host)?;
            if graphs
                && self.active.get()?.as_ref() == Some(key)
                && let Some(active) = self.selection.active().get()?
                && !editor.modules.borrow().contains(&active)
            {
                self.selection.clear()?;
            }
        }
        // Parameters outside instrument graphs have no instrument canvas.
        let data = new.document().data();
        let prior = old.document().data();
        if data.master != prior.master
            || data.returns != prior.returns
            || data.mod_grids != prior.mod_grids
            || data.note_graphs != prior.note_graphs
        {
            refresh_parameters(ui, owner, &root)?;
        }
        Ok(())
    }

    /// Gives a canvas to every instrument that has been added to the project.
    fn adopt(
        self: &Rc<Self>,
        ui: &mut Runtime,
        owner: &SongOwner,
        new: &ProjectSnapshot,
        root: &WidgetId,
    ) -> Result<(), Error> {
        let data = new.document().data();
        let mut added = Vec::new();
        let mut slots: Vec<_> = (self.instruments.borrow().keys())
            .map(|key| Slot::element(key, None))
            .collect();
        for instance in &data.instruments {
            if self.editor(&Instruments::key(instance.id)).is_some() {
                continue;
            }
            let shared = instruments::Shared {
                owner,
                navigation: &self.navigation,
                editing: &self.editing,
                feedback: &self.feedback,
                action_status: &self.action_status,
                monitor: &self.monitor,
            };
            let (key, editor, slot) = instruments::one(ui, shared, data, instance)?;
            self.follow_gestures(&key, &editor);
            slots.push(slot);
            added.push((key, Rc::new(editor)));
        }
        if added.is_empty() {
            return Ok(());
        }
        let view = (ui.find_descendant(root, "patch-view")?).ok_or("Missing Patch Editor")?;
        let host = (ui.find_descendant(&view, "canvas")?).ok_or("Missing canvas")?;
        ui.reconcile_children(&host, slots)?;
        self.instruments.borrow_mut().extend(added);
        // The list skipped them while they had no canvas.
        self.follow(new)?;
        let active = self.active.get()?;
        self.roster.tree.selection().set_active(active.clone())?;
        if self.module()?.is_none() {
            self.show_instrument(active.as_deref())?;
        }
        Ok(())
    }

    /// Adds an instrument with its track, shows it and returns its name.
    pub(in crate::app) fn add_instrument(
        self: &Rc<Self>,
        ui: &mut Runtime,
    ) -> Result<String, Error> {
        let owner = &self.song;
        let old = owner.borrow().core.snapshot();
        let present = &old.document().data().instruments;
        let draft = crate::app::starter::instrument(present)?;
        let name = draft.name.clone();
        let edit = ProjectOperation::CreateInstrument(Box::new(draft));
        self.commit(ui, owner, &old, vec![edit])?;
        let new = owner.borrow().core.snapshot();
        let mut instruments = new.document().data().instruments.iter();
        let added = instruments
            .find(|entry| present.iter().all(|other| other.id != entry.id))
            .ok_or("Instrument removed")?;
        self.choose_instrument(added.id)?;
        Ok(name)
    }

    /// Removes the instrument on the canvas, unless something still uses it.
    pub(in crate::app) fn remove_instrument(
        self: &Rc<Self>,
        ui: &mut Runtime,
        instrument: &str,
    ) -> Result<(), Message> {
        let editor = self
            .editor(instrument)
            .ok_or("Select an instrument first")?;
        let owner = &editor.song;
        let old = owner.borrow().core.snapshot();
        let edits = crate::app::removal::instrument(&old, editor.id)?;
        if owner.borrow().script_differs(editor.id, &old)? {
            return Err("Apply or revert the text in the Script editor first".into());
        }
        Ok(self.commit(ui, owner, &old, edits)?)
    }

    /// Removes the selected module from the instrument on the canvas.
    pub(in crate::app) fn remove_module(self: &Rc<Self>, ui: &mut Runtime) -> Result<(), Message> {
        let selected = self.module()?;
        let node = selected.and_then(|key| crate::views::graph::selection_node(&key));
        let node = node.ok_or("Select a module first")?;
        let active = self.active.get()?.ok_or("Select an instrument first")?;
        let editor = self.editor(&active).ok_or("Select an instrument first")?;
        let owner = &editor.song;
        let old = owner.borrow().core.snapshot();
        let data = old.document().data();
        let instance = (data.instruments.iter().find(|entry| entry.id == editor.id))
            .ok_or("Instrument removed")?;
        let channel = &instance.channel;
        let container = if instance.patch.graph.node(node).is_some() {
            perty_project::document::DspContainer::Patch(&instance.patch.graph)
        } else if channel.inserts.node(node).is_some() {
            perty_project::document::DspContainer::Chain(
                &channel.inserts,
                perty_project::graph::DspGraphRole::Channel,
            )
        } else {
            return Err("Module removed".into());
        };
        let shown = (self.editing.get()?)
            .is_some_and(|shown| container.module_of_script(shown.node) == Some(node));
        if shown && owner.borrow().script_differs(editor.id, &old)? {
            return Err("Apply or revert the text in the Script editor first".into());
        }
        let edits = match container {
            perty_project::document::DspContainer::Patch(graph) => {
                crate::app::removal::module(data, graph, editor.id, node)?
            }
            perty_project::document::DspContainer::Chain(chain, _) => {
                crate::app::removal::effect(data, chain.id, editor.id, node)?
            }
        };
        self.commit(ui, owner, &old, edits)?;
        if shown {
            self.close_script(&owner.borrow())?;
        }
        Ok(())
    }

    fn close_script(&self, song: &Song) -> Result<(), RuntimeError> {
        self.editing.set(None)?;
        self.feedback.set(None)?;
        song.script_draft.replace(None);
        Ok(())
    }

    /// Applies an edit and shows it, or takes it back if a view fails.
    fn commit(
        self: &Rc<Self>,
        ui: &mut Runtime,
        owner: &Rc<RefCell<Song>>,
        old: &ProjectSnapshot,
        edits: Vec<perty_project::authoring::operations::ProjectOperation>,
    ) -> Result<(), Error> {
        owner.borrow_mut().apply_all(AtomicEdit::new(edits))?;
        let show = |ui: &mut Runtime, old: &ProjectSnapshot| {
            self.project_history(ui, owner, old)?;
            // The Scope menu of Mod Grid lists the tracks.
            self.grids.history(ui, old)
        };
        let Err(error) = show(ui, old) else {
            return Ok(());
        };
        let new = owner.borrow().core.snapshot();
        let restored = crate::song::restore(&mut owner.borrow_mut(), new.revision());
        restored.and_then(|()| show(ui, &new))?;
        Err(error)
    }

    /// Empties the canvas of a removed instrument. Its place stays, because undo
    /// brings the instrument back.
    fn retire(
        &self,
        ui: &mut Runtime,
        key: &str,
        editor: &InstrumentEditor,
        root: &WidgetId,
        old: &ProjectSnapshot,
    ) -> Result<(), Error> {
        let host = ui
            .find_descendant(root, &format!("slot-{key}"))?
            .ok_or("Missing canvas")?;
        ui.reconcile_children(&host, vec![Label::new("").key("removed")])?;
        // Redo can remove an instrument whose Script has unapplied text. Keep that text.
        let shown = self.editing.get()?;
        if shown.is_some_and(|shown| shown.instrument == key)
            && !editor.song.borrow().script_differs(editor.id, old)?
        {
            self.close_script(&editor.song.borrow())?;
        }
        Ok(())
    }

    pub(super) fn rebuild(
        &self,
        ui: &mut Runtime,
        key: &str,
        editor: &InstrumentEditor,
        snapshot: &ProjectSnapshot,
        host: &WidgetId,
    ) -> Result<(), Error> {
        let data = snapshot.document().data();
        let instance = data
            .instruments
            .iter()
            .find(|i| i.id == editor.id)
            .ok_or("Instrument removed")?;
        let revision = snapshot.revision().ordinal();
        let mut canvas = patch::instrument(
            ui,
            editor.song.clone(),
            instance,
            &crate::views::patch::saved_positions(data, instance),
            crate::views::patch::Surroundings {
                navigation: &self.navigation,
                monitor: &self.monitor,
                edit: Some(editor.edit.clone()),
                origin: editor.memory.origin(),
            },
        )?;
        canvas.restore_session(editor.memory.clone())?;
        canvas.view_actions(editor.actions.clone());
        let modules = canvas.modules();
        let visible = self.active.get()?.as_deref() == Some(key);
        if visible {
            self.browser
                .set(pert_ui::ListSource::new(modules.clone()))?;
        }
        if let Err(error) = ui.reconcile_children(
            host,
            vec![Element::new(format!("patch-{}", revision.as_u64()), canvas)],
        ) {
            if visible {
                self.browser
                    .set(pert_ui::ListSource::new(editor.modules.borrow().clone()))?;
            }
            return Err(error.into());
        }
        editor.modules.replace(modules);
        *editor.entries.borrow_mut() = entries(instance);
        Ok(())
    }
}

/// The keys from `host` to the widget that has the focus, if it is inside.
fn focused_path(ui: &Runtime, host: &WidgetId) -> Result<Option<Vec<String>>, RuntimeError> {
    fn search(
        ui: &Runtime,
        at: &WidgetId,
        focused: &WidgetId,
        path: &mut Vec<String>,
    ) -> Result<bool, RuntimeError> {
        for child in ui.children(at)? {
            path.push(ui.key(&child)?.to_owned());
            if child == *focused || search(ui, &child, focused, path)? {
                return Ok(true);
            }
            path.pop();
        }
        Ok(false)
    }
    let mut path = Vec::new();
    let Some(focused) = ui.focused() else {
        return Ok(None);
    };
    Ok(search(ui, host, &focused, &mut path)?.then_some(path))
}

/// Gives the focus back to the control that made the edit, in the canvas that replaced its own.
fn restore_focus(ui: &mut Runtime, host: &WidgetId, path: &[String]) -> Result<(), RuntimeError> {
    // What was just built cannot take the focus before it is shown.
    ui.flush(ui.now())?;
    // The canvas itself has a new key.
    let Some(mut at) = ui.children(host)?.into_iter().next() else {
        return Ok(());
    };
    for key in path.iter().skip(1) {
        let mut found = None;
        for child in ui.children(&at)? {
            if ui.key(&child)? == key {
                found = Some(child);
                break;
            }
        }
        let Some(child) = found else {
            return Ok(());
        };
        at = child;
    }
    if ui.can_focus(&at)? {
        ui.focus(&at)?;
    }
    Ok(())
}

pub(in crate::app) fn refresh_parameters(
    ui: &mut Runtime,
    owner: &SongOwner,
    root: &WidgetId,
) -> Result<(), Error> {
    let new = owner.borrow().core.snapshot();
    let host = ui
        .find_descendant(root, "parameter-host")?
        .ok_or("Missing project parameters")?;
    let mut live = crate::views::module::Live::default();
    let view = crate::views::module::project_parameters(ui, owner, &mut live)?;
    ui.reconcile_children(
        &host,
        vec![
            Retained::new(view, live).key(format!("graphs-{}", new.revision().ordinal().as_u64())),
        ],
    )?;
    Ok(())
}
