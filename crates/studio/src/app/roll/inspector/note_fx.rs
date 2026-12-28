//! The Note Grid of a pattern or of notes.
use super::*;
use crate::app::workspace::{Editor, Visit};
use perty_project::identity::GraphId;

/// Whose Note Grid is shown.
pub(super) struct Bound {
    /// None when the notes have different ones.
    pub graph: Option<Option<GraphId>>,
    pub pattern: PatternId,
    /// The first of the notes, or none for the pattern.
    pub note: Option<NoteId>,
}

impl Form {
    /// A choice among the Note Grids of the project, and a button that opens the chosen one.
    pub(super) fn note_fx(
        &self,
        ui: &impl StateOwner,
        s: &ProjectSnapshot,
        desk: &Desk,
        bound: &Bound,
        help: &'static str,
        edit: impl Fn(&ProjectSnapshot, Option<GraphId>) -> Edits + 'static,
    ) -> Result<Vec<Property>, Error> {
        let initial = bound.graph;
        let graphs = &s.document().data().note_graphs;
        let mixed = initial.is_none().then(|| pert_ui::Choice::new(None, "—"));
        let choices = mixed
            .into_iter()
            .chain([pert_ui::Choice::new(Some(None), "None")])
            .chain(graphs.iter().map(|grid| {
                // Names need not differ.
                let name = format!("{} · {}", grid.name, grid.id.as_u64());
                pert_ui::Choice::new(Some(Some(grid.id)), name)
            }));
        let choices: Vec<_> = choices.collect();
        let signal = ui.signal(initial);
        let form = self.clone();
        let views = desk.views.clone();
        let edit = Rc::new(edit);
        let select =
            pert_ui::Select::new(ui, signal.clone(), choices)?.on_change(move |cx, selected| {
                let Some(graph) = *selected else {
                    return Ok(());
                };
                let (form, views, edit) = (form.clone(), views.clone(), edit.clone());
                let signal = signal.clone();
                // The Note Grid view tells who uses its grid, so it must follow.
                cx.defer(move |ui| {
                    if !form.commit(|s| edit(s, graph), |ops| views.apply(ui, ops))? {
                        signal.set(initial)?;
                    }
                    Ok(())
                })?;
                Ok(())
            });
        let mut rows = vec![Property::new(
            "graph",
            "Note Grid",
            toolbar::explained("music-graph", select, help),
        )];
        if let Some(Some(graph)) = bound.graph {
            let target = Object::NoteFx(bound.pattern, bound.note, graph);
            let nav = desk.nav.clone();
            let open = Button::new("Open", move |cx| {
                let nav = nav.clone();
                cx.defer(move |ui| nav.show(ui, Editor::Object(target), Visit::Open))?;
                Ok(())
            });
            rows.push(Property::new(
                "open-graph",
                "Edit it",
                toolbar::explained("music-open-graph", open, "Open this Note Grid to edit it"),
            ));
        }
        Ok(rows)
    }
}
