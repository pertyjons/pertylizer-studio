//! Reuse the pattern property edit so pattern and grid views share history.
use super::*;
use pert_ui::{Menu, MenuItem};
use perty_project::{
    authoring::operations::{MusicalEdit, PatternProperties, PatternTarget},
    identity::PatternId,
};

impl Editors {
    pub(super) fn patterns(
        self: &Rc<Self>,
        ui: &impl pert_ui::StateOwner,
        graph: GraphId,
        status: &Signal<String>,
    ) -> Result<Option<Element>, Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let mut items = Vec::new();
        for pattern in &snapshot.document().data().patterns {
            if pattern.note_graph.is_some_and(|id| id != graph) {
                continue;
            }
            let id = pattern.id;
            let bound = pattern.note_graph.is_some();
            let action = if bound { "Unbind" } else { "Bind" };
            let label = format!("{action} · {} · {}", pattern.name, id.as_u64());
            let weak = Rc::downgrade(self);
            let status = status.clone();
            items.push(MenuItem::new(
                format!("pattern-{}", id.as_u64()),
                label,
                move |cx| {
                    let (weak, status) = (weak.clone(), status.clone());
                    cx.defer(move |ui| {
                        if let Some(editors) = weak.upgrade()
                            && let Err(error) = editors.bind(ui, graph, id, bound)
                        {
                            status.set(error.to_string())?;
                        }
                        Ok(())
                    })?;
                    Ok(())
                },
            ));
        }
        if items.is_empty() {
            return Ok(None);
        }
        Ok(Some(
            Menu::new(ui, "Patterns", items)?.key("pattern-bindings"),
        ))
    }

    pub(in crate::app) fn bind(
        self: &Rc<Self>,
        ui: &mut Runtime,
        graph: GraphId,
        id: PatternId,
        bound: bool,
    ) -> Result<(), Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        let pattern = snapshot
            .document()
            .data()
            .patterns
            .iter()
            .find(|p| p.id == id)
            .ok_or("Missing pattern")?;
        if pattern.note_graph != bound.then_some(graph) {
            return Err("The pattern binding changed. Reopen the grid.".into());
        }
        let properties = PatternProperties {
            name: pattern.name.clone(),
            description: pattern.description.clone(),
            length: pattern.length,
            note_graph: (!bound).then_some(graph),
        };
        let change = ProjectOperation::Musical(MusicalEdit::SetPatternProperties {
            pattern: PatternTarget::Existing(id),
            properties,
        });
        let seed = (!bound).then(|| crate::app::seed::missing(&snapshot));
        self.commit(
            ui,
            Workspace::Notes,
            seed.flatten().into_iter().chain([change]).collect(),
            (!bound).then_some(Object::NoteFx(id, None, graph)),
        )
    }
}
