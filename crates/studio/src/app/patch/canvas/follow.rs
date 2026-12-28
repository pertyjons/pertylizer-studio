//! Projects document changes onto the mounted canvas.
use super::*;

impl Palette {
    /// Brings instrument names and settings to the project's values.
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
        self.roster
            .context
            .rename(instruments.iter().map(|i| (i.id, i.name.clone())).collect())?;
        let mut regrouped = false;
        // Refresh every editor even if a control fails. Report the first
        // failure to the caller, just as each instrument does for its controls.
        let mut outcome = Ok(());
        for instance in instruments {
            let key = crate::app::context::Instruments::key(instance.id);
            if let Some(editor) = self.instruments.get(&key) {
                outcome = outcome.and(editor.settings.follow(instance));
            }
            let mut items = self.roster.items.borrow_mut();
            if let Some(item) = items.iter_mut().find(|item| item.key == key)
                && (item.name != instance.name || item.category != instance.category)
            {
                item.name.clone_from(&instance.name);
                item.category = instance.category;
                regrouped = true;
            }
        }
        if regrouped {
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
        outcome
    }

    /// Rebuild changed instruments, including those hidden by another tab.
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

    pub(in crate::app) fn project_history(
        &self,
        ui: &mut Runtime,
        owner: &Rc<RefCell<Song>>,
        old: &ProjectSnapshot,
    ) -> Result<(), Error> {
        self.action_status.set(String::new())?;
        let new = owner.borrow().core.snapshot();
        let root = self.root.borrow().clone().ok_or("Studio is closed")?;
        for (key, editor) in &self.instruments {
            let instance = |snapshot: &ProjectSnapshot| {
                let data = snapshot.document().data();
                let instance = data.instruments.iter().find(|i| i.id == editor.id)?;
                let saved = crate::views::patch::saved_positions(data, instance);
                Some((instance.clone(), saved))
            };
            let (current, positions) = instance(&new).ok_or("Missing instrument")?;
            let (graphs, moved) = match instance(old) {
                Some((prior, saved)) => (
                    prior.patch.graph != current.patch.graph
                        || prior.channel.inserts != current.channel.inserts
                        || prior.channel.insert_order != current.channel.insert_order,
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
        Ok(())
    }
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
