//! The Start page: the editors between the lists of projects and instruments and the
//! details of what is chosen there.
mod details;
mod recent;
use super::{
    Session,
    files::{self, Opener, Source, examples},
    preview::Workspace,
    roll::panels::source::BrowserRow,
    workspace::*,
};
use crate::{
    components::{panels, toolbar},
    document::Offer,
};
use pert_ui::{Dynamic, Link, ToolWindow, ToolWindowController, prelude::*};
use perty_project::identity::InstrumentId;
use std::{path::PathBuf, rc::Rc};

pub(super) fn view(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let controller = ToolWindowController::new();
    let icons = &session.nav.icons;
    let picked = ui.signal(None);
    let order = ui.signal(session.instruments.by_recency()?);
    let (opener, context, sorted) = (
        session.opener.clone(),
        session.instruments.clone(),
        order.clone(),
    );
    session.nav.on_start.replace(Some(Rc::new(move || {
        opener.recent().refresh()?;
        sorted.set(context.by_recency()?)
    })));
    Ok(panels::editor(page(ui, session)?, &controller, icons)
        .detachable(false)
        .window(recent::window(ui, session, &controller, &picked)?.expanded(true))
        .window(instruments(ui, session, &controller, &picked, &order)?.expanded(true))
        .window(details::window(ui, session, &controller, &picked)?.expanded(true))
        .key("start-layout"))
}

/// The project's instruments, the latest chosen first. They are put in order when Start
/// is opened, so that a click never moves the rows under the pointer.
fn instruments(
    ui: &Runtime,
    session: &Session,
    controller: &ToolWindowController,
    picked: &Signal<Option<PathBuf>>,
    order: &Signal<Vec<InstrumentId>>,
) -> Result<ToolWindow, RuntimeError> {
    let context = &session.instruments;
    let (choose, picked) = (session.choose_instrument(), picked.clone());
    let source = ReadSignal::combine(
        (
            &controller.expanded_binding(ui, "start-instruments")?,
            &order.read_only(),
            &context.names(),
            &context.chosen(),
        ),
        |(open, order, names, chosen)| open.then(|| (order.clone(), names.clone(), *chosen)),
    )?;
    let list = Dynamic::new(source, move |_, state| {
        let Some((order, names, chosen)) = state else {
            return Label::new("").key("closed");
        };
        if names.is_empty() {
            return Label::new("No instruments").key("empty");
        }
        // An instrument added since then comes last.
        let added = names.keys().filter(|id| !order.contains(id));
        let rows = order.iter().chain(added).filter_map(|id| {
            let (id, name) = names.get_key_value(id)?;
            let (id, choose, picked) = (*id, choose.clone(), picked.clone());
            let row = BrowserRow {
                transfer: None,
                help: format!("Instrument {} · {name}", id.as_u64()),
                name: format!("{} · {name}", id.as_u64()),
                usage: None,
                selected: *chosen == Some(id),
            };
            Some(
                row.build(format!("start-instrument-{}", id.as_u64()), move || {
                    picked.set(None)?;
                    choose(id)
                }),
            )
        });
        Column::new(rows.collect::<Vec<_>>())
            .gap(1)
            .align(pert_ui::Align::Stretch)
            .key("instrument-rows")
    });
    Ok(panels::browser(
        "start-instruments",
        "Instruments",
        ScrollArea::new(list.key("instrument-list")).key("instrument-scroll"),
        session.nav.icons.piano.clone(),
    )
    .group(pert_ui::StripeGroup::End))
}

/// Ways to begin, above what each editor is for.
fn page(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let opener = &session.opener;
    let new = toolbar::explained(
        "new-project",
        Button::new("New project", open(opener, || Source::New)),
        "Start a song with one instrument and an empty pattern",
    );
    let examples = toolbar::explained(
        "examples",
        pert_ui::Menu::new(ui, "Open example", examples::menu(opener))?,
        "Open a copy of a song or demonstration that comes with Studio",
    );
    let page = Column::new([
        Label::new("Pertylizer Studio")
            .style(pert_ui::TextStyle::Heading)
            .key("title"),
        offers(opener),
        Row::new([new, examples]).gap(panels::INSET).key("begin"),
        editors(&session.nav)?,
        Label::new(
            "Open and save projects from the File menu.\nDrag a tab out to give it its own window. Close the window to put it back.",
        )
        .color_role(pert_ui::ColorRole::Muted)
        .key("tips"),
    ])
    .gap(20)
    .align(pert_ui::Align::Stretch)
    .key("page");
    Ok(pert_ui::ScrollArea::new(pert_ui::Container::page(page).key("inset")).key("welcome"))
}

fn open(
    opener: &Opener,
    source: impl Fn() -> Source + 'static,
) -> impl FnMut(&mut EventContext) -> Result<(), RuntimeError> + 'static {
    let opener = opener.clone();
    move |cx| opener.open(cx, source(), Some(opener.revision()))
}

/// Work from an earlier session that was not saved. It takes no room when there is none.
fn offers(opener: &Opener) -> Element {
    let held = opener.clone();
    Dynamic::new(opener.offer(), move |_, offer| match offer {
        Some(offer) => self::offer(&held, offer),
        None => Column::new([]).key("none"),
    })
    .key("recovery")
}

fn offer(opener: &Opener, offer: &Offer) -> Element {
    let mut actions = Vec::new();
    if offer.name.is_some() {
        let held = offer.clone();
        actions.push(toolbar::explained(
            "recover",
            Button::new(
                "Recover",
                open(opener, move || Source::Recovery(held.clone())),
            ),
            "Open the recovered work instead of the current project",
        ));
    }
    let keep = opener.clone();
    actions.push(toolbar::explained(
        "keep-recovery",
        Button::new("Keep for later", move |_| keep.keep_offer()),
        "Leave the recovery file. Studio offers it again the next time it starts",
    ));
    let (discard, held) = (opener.clone(), offer.clone());
    actions.push(toolbar::explained(
        "discard-recovery",
        Button::new("Discard…", move |cx| {
            discard.discard_offer(cx, held.clone())
        }),
        "Remove the recovery file",
    ));
    Column::new([
        Label::new(files::describe(offer)).key("offer-text"),
        Row::new(actions).gap(panels::INSET).key("offer-actions"),
    ])
    .gap(panels::INSET)
    .align(pert_ui::Align::Stretch)
    .key("offer")
}

/// What each editor is for, and a way into it.
fn editors(nav: &Navigation) -> Result<Element, RuntimeError> {
    let entries = [
        (Editor::Patch, "Build an instrument from modules and cables"),
        (
            Editor::Preview(Workspace::Patterns),
            "Write notes in a piano roll or tracker",
        ),
        (
            Editor::Preview(Workspace::Arrangement),
            "Place patterns on tracks to make a song",
        ),
        (
            Editor::Preview(Workspace::Mixer),
            "Balance the tracks and the master",
        ),
        (
            Editor::Preview(Workspace::Notes),
            "Process a pattern's notes with modules",
        ),
        (
            Editor::Preview(Workspace::Modulation),
            "Modulate the project with modules",
        ),
        (
            Editor::Preview(Workspace::Samples),
            "Import samples and map them to keys",
        ),
        (
            Editor::Preview(Workspace::Analyze),
            "Inspect waveform, spectrum and levels",
        ),
    ];
    let rows = entries.into_iter().flat_map(|(editor, purpose)| {
        let (key, title) = editor.destination();
        let open = Link::new(title, nav.open(editor)).leading_icon(editor.icon(&nav.icons));
        [
            Row::new([toolbar::explained(
                &format!("start-{key}"),
                open,
                format!("Open {title}"),
            )])
            .key(format!("link-{key}")),
            Label::new(purpose)
                .color_role(pert_ui::ColorRole::Muted)
                .key(format!("purpose-{key}")),
        ]
    });
    let columns = [pert_ui::Track::CONTENT, pert_ui::Track::weighted(1.)?];
    Ok(pert_ui::Grid::new(columns, rows)?.gap(12).key("editors"))
}

#[cfg(test)]
mod tests;
