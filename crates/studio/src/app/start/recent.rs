//! The recent projects, and what can be done with the one picked in the list.
use super::{Session, details};
use crate::{
    app::{
        files::{Opener, Source, recent::Project},
        roll::panels::source::BrowserRow,
    },
    components::{panels, toolbar},
};
use pert_ui::{Dynamic, ToolWindow, ToolWindowController, prelude::*};
use std::path::PathBuf;

pub(super) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    picked: &Signal<Option<PathBuf>>,
) -> Result<ToolWindow, RuntimeError> {
    let (opener, pick) = (&session.opener, picked.clone());
    let source = ReadSignal::combine(
        (
            &controller.expanded_binding(ui, "start-projects")?,
            &opener.recent().projects(),
            &picked.read_only(),
            &opener.active(),
        ),
        |(open, projects, picked, active)| {
            open.then(|| (projects.clone(), picked.clone(), active.clone()))
        },
    )?;
    let list = Dynamic::new(source, move |_, state| {
        let Some((projects, picked, active)) = state else {
            return Label::new("").key("closed");
        };
        if projects.is_empty() {
            return panels::inspector::empty("Projects that you open or save are listed here.");
        }
        let rows = projects.iter().enumerate().map(|(at, project)| {
            let (path, pick) = (project.path.clone(), pick.clone());
            BrowserRow {
                transfer: None,
                name: project.title(),
                help: path.display().to_string(),
                usage: (active.as_ref() == Some(&path)).then(|| "Open".to_owned()),
                selected: picked.as_ref() == Some(&path),
            }
            .build(format!("recent-{at}"), move || pick.set(Some(path.clone())))
        });
        Column::new(rows)
            .gap(1)
            .align(pert_ui::Align::Stretch)
            .key("project-rows")
    });
    Ok(panels::browser(
        "start-projects",
        "Recent projects",
        ScrollArea::new(list.key("project-list")).key("project-scroll"),
        session.nav.icons.project.clone(),
    ))
}

/// The picked project while the list has it, and whether it is the open one.
pub(super) fn shown(
    session: &Session,
    picked: &Signal<Option<PathBuf>>,
) -> Result<ReadSignal<Option<(Project, bool)>>, RuntimeError> {
    let opener = &session.opener;
    ReadSignal::combine(
        (
            &picked.read_only(),
            &opener.recent().projects(),
            &opener.active(),
        ),
        |(picked, projects, active)| {
            let project = projects.iter().find(|p| Some(&p.path) == picked.as_ref())?;
            Some((project.clone(), active.as_ref() == Some(&project.path)))
        },
    )
}

/// Describes the picked project. Whether its file still exists shows when it is opened,
/// because asking a slow disk here would hold up Studio. `name` edits the name of the
/// project when it is the open one.
pub(super) fn describe(opener: &Opener, project: &Project, name: Option<Element>) -> Vec<Element> {
    let mut rows = Vec::new();
    if name.is_some() {
        rows.push(Label::new("This project is open.").key("note"));
    } else {
        rows.push(actions(opener, project));
    }
    rows.extend(details::project(
        &project.summary,
        name.unwrap_or_else(|| details::heading(&project.summary.name)),
    ));
    rows.push(pert_ui::Divider::new().key("divider"));
    rows.push(
        Label::new(project.path.display().to_string())
            .color_role(pert_ui::ColorRole::Muted)
            .key("path"),
    );
    rows
}

fn actions(opener: &Opener, project: &Project) -> Element {
    let (opening, path) = (opener.clone(), project.path.clone());
    let open = Button::new("Open", move |cx| {
        opening.open(cx, Source::File(path.clone()), Some(opening.revision()))
    });
    let (opener, path) = (opener.clone(), project.path.clone());
    let forget = Button::new("Remove from list", move |_| opener.recent().forget(&path));
    Row::new([
        toolbar::explained(
            "open-project",
            open,
            "Open this project instead of the current one",
        ),
        toolbar::explained(
            "forget-project",
            forget,
            "Remove this project from the list and leave its file alone",
        ),
    ])
    .gap(panels::INSET)
    .key("actions")
}
