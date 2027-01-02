//! The Arrangement tab's own toolbar.
use super::*;
use crate::components::status::Message;
use crate::components::{interval::Geometry, toolbar};
use pert_ui::Icon;
use std::{cell::Cell, rc::Rc};

pub(super) fn header(
    ui: &Runtime,
    session: &Session,
    shared: &Shared,
    observed: Rc<Cell<Option<Geometry>>>,
    source: &ReadSignal<Option<PatternId>>,
    inspector: &roll::inspector::Inspector,
) -> Result<Element, RuntimeError> {
    let nav = &session.nav;
    let icons = &nav.icons.tools;
    let view = Workspace::Arrangement;
    let [earlier, later] = scroll(session, shared);
    toolbar::Tools::default()
        .subject(nav.objects.navigator(nav, view)?)?
        .group([
            add_track(session, shared)?,
            toolbar::action(
                "arrangement-add-instrument",
                nav.icons.piano.clone(),
                "Add instrument",
                crate::app::patch::ADD_INSTRUMENT,
                true,
                crate::app::patch::add_instrument(
                    &session.projection,
                    &shared.message,
                    last_track(session, shared),
                ),
            ),
            remove_track(session, shared, inspector)?,
            remove_placement(session, shared, observed)?,
        ])
        .group(source::pattern(session, shared, source, inspector)?)
        .group(source::clip(session, shared)?)
        .secondary([
            earlier,
            later,
            more_tracks(session, shared),
            add_section(session, shared),
            toolbar::toggle(
                "meter-row",
                &shared.meter.shown,
                nav.icons.time_signature.clone(),
                "Show the meter of the song, and change it in a row above the tracks",
            ),
            toolbar::toggle(
                "tempo-row",
                &shared.tempo.shown,
                Icon::Timer,
                "Show the tempo of the song, and change it in a row above the tracks",
            ),
        ])
        .group([
            toolbar::toggle(
                "follow-song",
                &shared.follow,
                icons.follow_playhead.clone(),
                "Scroll along with the playhead",
            ),
            toolbar::toggle(
                "follow-clips",
                &shared.patterns,
                nav.icons.follow_selection.clone(),
                "Select each clip as it plays",
            ),
        ])
        .links([
            nav.objects.related(nav, view),
            nav.link(Editor::Preview(Workspace::Mixer)),
        ])
        .build(ui, "arrangement-tools")
}

fn add_section(session: &Session, shared: &Shared) -> Element {
    let sections = shared.sections.clone();
    toolbar::action(
        "add-section",
        session.nav.icons.timeline_marker.clone(),
        "Add section",
        "Add a section of four bars after the last one",
        true,
        move |_| sections.append(),
    )
}

fn scroll(session: &Session, shared: &Shared) -> [Element; 2] {
    let icons = &session.nav.icons.tools;
    [
        (false, "Earlier", "earlier", icons.scroll_back.clone()),
        (true, "Later", "later", icons.scroll_forward.clone()),
    ]
    .map(|(forward, name, key, icon)| {
        let at = shared.start.clone();
        let tracking = shared.follow.clone();
        let feedback = shared.message.clone();
        let help = format!("Scroll four whole notes {}", name.to_lowercase());
        toolbar::action(key, icon, name, help, true, move |_| {
            tracking.set(false)?;
            let delta = if forward { 1 } else { -1 };
            at.set(at.get()?.saturating_add(delta))?;
            feedback.set(Message::default())
        })
    })
}

fn more_tracks(session: &Session, shared: &Shared) -> Element {
    let owner = session.owner.clone();
    let page = shared.offset.clone();
    let help = "Show the next tracks, then start over from the first";
    toolbar::action(
        "more-tracks",
        Icon::ChevronDown,
        "More tracks",
        help,
        true,
        move |_| {
            let next = page.get()? + usize::from(ROWS);
            page.set(
                if next < edit::tracks(&owner.borrow().core.snapshot()).count() {
                    next
                } else {
                    0
                },
            )
        },
    )
}

/// Shows the last track, which is where a new one is.
fn last_track(
    session: &Session,
    shared: &Shared,
) -> impl Fn() -> Result<(), RuntimeError> + Clone + 'static {
    let (owner, page) = (session.owner.clone(), shared.offset.clone());
    let reveal = shared.reveal_track.clone();
    move || {
        let snapshot = owner.borrow().core.snapshot();
        let Some((row, track)) = edit::tracks(&snapshot).enumerate().last() else {
            return Ok(());
        };
        // The page is where More tracks goes on from.
        page.set(row / usize::from(ROWS) * usize::from(ROWS))?;
        reveal.set(Some(track.id))
    }
}

fn add_track(session: &Session, shared: &Shared) -> Result<Element, RuntimeError> {
    let (views, reveal) = (session.views(), last_track(session, shared));
    let target = session.instruments.target();
    let feedback = shared.message.clone();
    let icon = session.nav.icons.tools.track_add.clone();
    let help = "Add a track that plays the active instrument";
    Ok(toolbar::primary(
        "add-track",
        icon,
        "Add track",
        help,
        move |cx| {
            let Some(id) = target.get()? else {
                return feedback.set("Choose an instrument in the transport".into());
            };
            let (views, reveal, feedback) = (views.clone(), reveal.clone(), feedback.clone());
            cx.defer(move |ui| {
                let snapshot = views.snapshot();
                let added = edit::add_track(&snapshot, id).and_then(|op| views.apply(ui, vec![op]));
                if let Err(e) = added {
                    return feedback.set(Message::error(e));
                }
                reveal()?;
                let data = snapshot.document().data();
                let name = data.instruments.iter().find(|i| i.id == id);
                feedback.set(Message::info(name.map_or_else(
                    || "Added track".to_owned(),
                    |i| format!("Added track for {}", i.name),
                )))
            })?;
            Ok(())
        },
    ))
}

fn remove_track(
    session: &Session,
    shared: &Shared,
    inspector: &roll::inspector::Inspector,
) -> Result<Element, RuntimeError> {
    // The track that the Inspector shows. A clip that was clicked later takes its place.
    let selected = (inspector.subject(&session.nav.objects)?).map(|subject| match subject {
        crate::app::curves::Subject::Arrangement { track, .. } => *track,
        crate::app::curves::Subject::Pattern(_) | crate::app::curves::Subject::Project => None,
    })?;
    let enabled = selected.map(Option::is_some)?;
    let views = session.views();
    let (feedback, page) = (shared.message.clone(), shared.offset.clone());
    Ok(toolbar::action(
        "remove-track",
        session.nav.icons.tools.track_remove.clone(),
        "Remove track",
        "Remove the track you clicked, with its clips. The patterns stay in the project",
        enabled,
        move |cx| {
            let Some(id) = selected.get()? else {
                return feedback.set("Click a track's name first".into());
            };
            let (views, feedback, page) = (views.clone(), feedback.clone(), page.clone());
            cx.defer(move |ui| {
                let ops = crate::app::removal::track(&views.snapshot(), id);
                if let Err(error) = ops.and_then(|ops| Ok(views.apply(ui, ops)?)) {
                    return feedback.set(error);
                }
                // The page can have lost its only track.
                let last = edit::tracks(&views.snapshot()).count().saturating_sub(1);
                let first = last / usize::from(ROWS) * usize::from(ROWS);
                if page.get()? > first {
                    page.set(first)?;
                }
                feedback.set(Message::info("Track removed. Patterns retained"))
            })?;
            Ok(())
        },
    ))
}

fn remove_placement(
    session: &Session,
    shared: &Shared,
    observed: Rc<Cell<Option<Geometry>>>,
) -> Result<Element, RuntimeError> {
    let selected = session.nav.objects.placement()?.map(Option::is_some)?;
    let help = "Remove the selected clip. Its pattern stays in the project";
    let owner = session.owner.clone();
    let browser = session.nav.objects.clone();
    let feedback = shared.message.clone();
    Ok(toolbar::action(
        "remove-placement",
        Icon::Delete,
        "Remove clip",
        help,
        selected,
        move |_| {
            let Some(Object::Placement(id)) = browser.current(Workspace::Arrangement)? else {
                return feedback.set("Select a placement first".into());
            };
            let snapshot = owner.borrow().core.snapshot();
            let visible = observed.get().is_some_and(|g| shows(g, &snapshot, id));
            if !visible {
                return feedback.set("Choose a visible placement to remove".into());
            }
            let result = owner
                .borrow_mut()
                .apply(Op::Delete(DeleteEntity::Placement(id)));
            feedback.set(match result {
                Ok(()) => Message::info("Placement removed. Pattern retained"),
                Err(e) => Message::error(e),
            })
        },
    ))
}

/// Whether some part of a placement lies inside the timeline's columns and rows.
fn shows(g: Geometry, snapshot: &ProjectSnapshot, id: PlacementId) -> bool {
    let data = snapshot.document().data();
    data.placements.iter().any(|entry| {
        let Placement::Pattern(p) = entry else {
            return false;
        };
        if p.id != id {
            return false;
        }
        let length = p
            .length_override
            .map(TickSpan::as_u64)
            .or_else(|| {
                data.patterns
                    .iter()
                    .find(|item| item.id == p.pattern)
                    .map(|p| p.length.as_u64())
            })
            .unwrap_or(0);
        g.x(column(p.start.as_u64())) < LEFT + g.body.width()
            && g.x(column(p.start.as_u64().saturating_add(length))) > LEFT
            && edit::tracks(snapshot).enumerate().any(|(i, t)| {
                t.id == p.track && u32::try_from(i).is_ok_and(|r| g.visible_rows().contains(&r))
            })
    })
}
