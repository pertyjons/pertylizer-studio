//! The instrument chosen in the list and what the open project holds, or the recent
//! project picked instead.
use super::recent;
use crate::components::status::Message;
use crate::{
    app::{
        Session, SongOwner, files::recent::Summary, inspector::instrument::category_name,
        workspace::Editor,
    },
    components::{panels, toolbar},
};
use pert_ui::{
    Dynamic, InlineText, Link, Property, PropertyGrid, ToolEdge, ToolWindow, ToolWindowController,
    prelude::*,
};
use perty_project::{
    authoring::operations::ProjectOperation,
    document::{InstrumentInstance, ProjectCandidate, Track},
    identity::InstrumentId,
};

const WIDTH: u16 = 280;
const UNTITLED: &str = "Untitled project";

pub(super) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    picked: &Signal<Option<std::path::PathBuf>>,
) -> Result<ToolWindow, RuntimeError> {
    let (owner, nav) = (session.owner.clone(), session.nav.clone());
    let source = ReadSignal::combine(
        (
            &controller.expanded_binding(ui, "start-details")?,
            &nav.objects.revision(),
            &session.instruments.chosen(),
            &recent::shown(session, picked)?,
        ),
        |(open, revision, chosen, picked)| open.then(|| (*revision, *chosen, picked.clone())),
    )?;
    let icon = nav.icons.inspector.clone();
    let (opener, status) = (session.opener.clone(), nav.status.clone());
    let body = Dynamic::new(source, move |_, state| {
        let Some((_, chosen, picked)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let data = snapshot.document().data();
        let name = || song_name(&owner, &status, &data.metadata.name);
        if let Some((project, open)) = picked {
            return panels::form(recent::describe(&opener, project, open.then(name)));
        }
        let mut rows = Vec::new();
        // The choice comes first, because a project's description can be long.
        if let Some(instrument) = chosen.and_then(|id| find(data, id)) {
            let link = toolbar::explained(
                "open-instrument",
                Link::new("Open in Patch Editor", nav.open(Editor::Patch))
                    .leading_icon(nav.icons.patch_cable.clone()),
                "Show this instrument's modules and cables",
            );
            rows.extend(self::instrument(data, instrument));
            rows.push(Row::new([link]).key("open"));
            rows.push(pert_ui::Divider::new().key("divider"));
        }
        rows.extend(project(&Summary::of(data), name()));
        panels::form(rows)
    });
    Ok(ToolWindow::new(
        "start-details",
        "Details",
        ScrollArea::new(body.key("details")).key("details-scroll"),
    )
    .edge(ToolEdge::Right)
    .icon(icon)
    .extent(WIDTH.into()))
}

fn find(data: &ProjectCandidate, id: InstrumentId) -> Option<&InstrumentInstance> {
    data.instruments.iter().find(|entry| entry.id == id)
}

/// The name of the open project, which a double click opens for editing.
fn song_name(owner: &SongOwner, status: &crate::console::EditorStatus, name: &str) -> Element {
    let (owner, status) = (owner.clone(), status.clone());
    let field = InlineText::controlled(name, move |_, name| {
        let edit = ProjectOperation::SetSongName(name.trim().to_owned());
        match owner.borrow_mut().apply(edit) {
            Ok(()) => Ok(()),
            Err(error) => status.set(Message::error(format!("Name not changed · {error}"))),
        }
    })
    .style(TextStyle::Heading)
    .placeholder(UNTITLED);
    let field = field.key("project-name").with_label("Song name");
    pert_ui::Tooltip::new(field, "Double-click to rename the song").key("project-name-help")
}

/// The name of a project that is not open.
pub(super) fn heading(name: &str) -> Element {
    let name = if name.is_empty() { UNTITLED } else { name };
    title("project", name)
}

fn title(key: &str, name: &str) -> Element {
    Label::new(name.to_owned())
        .style(TextStyle::Heading)
        .key(format!("{key}-name"))
}

pub(super) fn project(summary: &Summary, name: Element) -> Vec<Element> {
    let facts = [
        ("author", "Author", summary.author.clone()),
        ("tracks", "Tracks", summary.tracks.to_string()),
        ("patterns", "Patterns", summary.patterns.to_string()),
        (
            "instruments",
            "Instruments",
            summary.instruments.to_string(),
        ),
    ];
    section("project", name, &summary.description, facts)
}

fn instrument(data: &ProjectCandidate, instrument: &InstrumentInstance) -> Vec<Element> {
    let tracks: Vec<_> = (data.tracks.iter())
        .filter_map(|track| match track {
            Track::Instrument(track) if track.instrument == Some(instrument.id) => {
                Some(track.metadata.name.as_str())
            }
            _ => None,
        })
        .collect();
    let modules = instrument.patch.graph.nodes.len() + instrument.channel.inserts.effects.len();
    let facts = [
        (
            "category",
            "Category",
            category_name(instrument.category).to_owned(),
        ),
        ("modules", "Modules", modules.to_string()),
        (
            "used-by",
            "Used by",
            if tracks.is_empty() {
                "No track".to_owned()
            } else {
                tracks.join(", ")
            },
        ),
    ];
    section(
        "instrument",
        title("instrument", &instrument.name),
        &instrument.description,
        facts,
    )
}

/// A title, its facts and its description. What the project leaves empty is left out.
fn section<const N: usize>(
    key: &str,
    title: Element,
    description: &str,
    facts: [(&'static str, &'static str, String); N],
) -> Vec<Element> {
    let mut rows = vec![title];
    let facts = (facts.into_iter())
        .filter(|(.., value)| !value.is_empty())
        .map(|(key, label, value)| Property::new(key, label, Label::new(value).key("value")));
    rows.push(PropertyGrid::new(facts).key(format!("{key}-facts")));
    if !description.is_empty() {
        rows.push(
            Label::new(description.to_owned())
                .color_role(pert_ui::ColorRole::Muted)
                .key(format!("{key}-description")),
        );
    }
    rows
}
