//! The instrument chosen in the list, and what the open project holds.
use crate::{
    app::{Session, inspector::instrument::category_name, workspace::Editor},
    components::{panels, toolbar},
};
use pert_ui::{
    Dynamic, Link, Property, PropertyGrid, ToolEdge, ToolWindow, ToolWindowController, prelude::*,
};
use perty_project::{
    document::{InstrumentInstance, ProjectCandidate, Track},
    identity::InstrumentId,
};

const WIDTH: u16 = 280;

pub(super) fn window(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
) -> Result<ToolWindow, RuntimeError> {
    let (owner, nav) = (session.owner.clone(), session.nav.clone());
    let source = ReadSignal::combine(
        (
            &controller.expanded_binding(ui, "start-details")?,
            &nav.objects.revision(),
            &session.instruments.chosen(),
        ),
        |(open, revision, chosen)| open.then_some((*revision, *chosen)),
    )?;
    let icon = nav.icons.inspector.clone();
    let body = Dynamic::new(source, move |_, state| {
        let Some((_, chosen)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let data = snapshot.document().data();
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
        rows.extend(project(data));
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

fn project(data: &ProjectCandidate) -> Vec<Element> {
    let metadata = &data.metadata;
    let author = match &metadata.author {
        Some(author) if metadata.song_author.is_empty() => &author.name,
        _ => &metadata.song_author,
    };
    let facts = [
        ("author", "Author", author.clone()),
        ("tracks", "Tracks", data.tracks.len().to_string()),
        ("patterns", "Patterns", data.patterns.len().to_string()),
        (
            "instruments",
            "Instruments",
            data.instruments.len().to_string(),
        ),
    ];
    let name = match metadata.name.as_str() {
        "" => "Untitled project",
        name => name,
    };
    section("project", name, &metadata.description, facts)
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
    let modules = instrument.patch.graph.nodes.len() + instrument.channel.inserts.nodes.len();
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
        &instrument.name,
        &instrument.description,
        facts,
    )
}

/// A name, its facts and its description. What the project leaves empty is left out.
fn section<const N: usize>(
    key: &str,
    name: &str,
    description: &str,
    facts: [(&'static str, &'static str, String); N],
) -> Vec<Element> {
    let mut rows = vec![
        Label::new(name.to_owned())
            .style(pert_ui::TextStyle::Heading)
            .key(format!("{key}-name")),
    ];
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
