//! The pattern workspace and its editor surface.
use super::*;
use crate::{
    app::curves::{self, Subject},
    components::{status, toolbar},
};
use pert_ui::Icon;

/// Characters of the loop instrument's name in the toolbar.
const INSTRUMENT_CHARS: usize = 14;

/// The ruler and overview, and at least eight points for each default pitch.
pub(super) const DOCKED_HEIGHT: f32 = TOP + 13. * 8.;

pub(in crate::app) fn view(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let nav = &session.nav;
    let selected = nav.objects.pattern()?;
    let message = ui.signal(String::new());
    let owner = session.owner.clone();
    let navigation = nav.clone();
    let feedback = message.clone();
    let inspector = inspector::Inspector::with(
        ui,
        session.pattern_tracker.clone(),
        session.pattern_panels.clone(),
    )?;
    let next = inspector.clone();
    let icons = &nav.icons;
    let help = "Create an empty one-bar pattern";
    let new = toolbar::primary("new-bar", Icon::Add, "New bar", help, move |_| {
        let before = owner.borrow().core.snapshot();
        let result =
            phrase::empty().and_then(|draft| owner.borrow_mut().apply(Op::CreatePattern(draft)));
        if let Err(e) = result {
            return feedback.set(e.to_string());
        }
        let after = owner.borrow().core.snapshot();
        let Some(p) = after.document().data().patterns.iter().find(|p| {
            !before
                .document()
                .data()
                .patterns
                .iter()
                .any(|old| old.id == p.id)
        }) else {
            return feedback.set("Created pattern not found".into());
        };
        if navigation.objects.select(Object::Pattern(p.id))?.is_none() {
            return feedback.set("Could not select the new bar".into());
        }
        navigation.visit(Editor::Object(Object::Pattern(p.id)))?;
        next.pattern(p.id)?;
        feedback.set(String::new())
    });
    let (views, doomed, feedback) = (session.views(), selected.clone(), message.clone());
    let remove = toolbar::action(
        "remove-pattern",
        Icon::Delete,
        "Remove pattern",
        "Remove this pattern from the project. Clips that play it have to go first",
        selected.map(Option::is_some)?,
        move |cx| {
            let Some(id) = doomed.get()? else {
                return feedback.set("Select a pattern first".into());
            };
            let (views, feedback) = (views.clone(), feedback.clone());
            cx.defer(move |ui| {
                let result = crate::app::removal::pattern(&views.snapshot(), id)
                    .and_then(|ops| views.apply(ui, ops));
                let refusal = |e| crate::app::removal::refusal("pattern", &e);
                feedback.set(result.err().map_or_else(String::new, refusal))
            })?;
            Ok(())
        },
    );
    let target = session.instruments.target();
    let names = session.instruments.names();
    let name = ReadSignal::combine((&target, &names), |(id, names)| {
        id.and_then(|id| names.get(&id))
            .map_or("Choose an instrument", String::as_str)
            .to_owned()
    })?;
    let audition = session.audition.clone();
    let owner = session.owner.clone();
    let pattern = selected.clone();
    let feedback = message.clone();
    let help = "Loop this pattern with the selected instrument";
    let play = toolbar::action(
        "loop-bar",
        Icon::PlayArrow,
        "Loop pattern",
        help,
        true,
        move |_| {
            let (Some(id), Some(instrument)) = (pattern.get()?, target.get()?) else {
                return feedback.set("Choose a pattern and instrument".into());
            };
            match Bar::read(&owner.borrow().core.snapshot(), id) {
                Ok(bar) => {
                    if audition.play_bar(instrument, bar)? {
                        feedback.set(String::new())
                    } else {
                        feedback.set("Could not start loop. Check the preview status".into())
                    }
                }
                Err(reason) => feedback.set(reason.into()),
            }
        },
    );
    let audition = session.audition.clone();
    let stop = toolbar::action(
        "stop-bar",
        Icon::Stop,
        "Stop loop",
        "Stop the pattern loop and all notes",
        true,
        move |_| audition.stop(),
    );
    let help =
        name.map(|name| format!("{name} · Plays the loop. Choose another in the transport"))?;
    // The readout has a fixed width, so a long name is shortened here.
    let shown = name.map(|name| {
        if name.chars().count() <= INSTRUMENT_CHARS {
            return name.clone();
        }
        let start: String = name.chars().take(INSTRUMENT_CHARS - 1).collect();
        format!("{}…", start.trim_end())
    })?;
    let instrument = toolbar::readout(
        "roll-instrument",
        icons.piano.clone(),
        shown,
        &"0".repeat(INSTRUMENT_CHARS),
        help,
    );
    let bar = toolbar::Tools::default()
        .subject(nav.objects.navigator(nav, Workspace::Patterns)?)?
        .group([new, play, stop])
        .secondary([remove])
        .secondary([instrument])
        .links([
            nav.objects.related(nav, Workspace::Patterns),
            nav.link(Editor::Preview(Workspace::Modulation)),
            nav.link(Editor::Preview(Workspace::Arrangement)),
        ]);
    let surface = surface(
        ui,
        session,
        selected,
        message.clone(),
        "note-editor",
        inspector.clone(),
        bar,
    )?;
    let hint = inspector.tracker.read_only().map(|tracker| {
        if *tracker {
            "Z S X D C … play · Tab changes voice · Backslash cycles starts · Shift selects a range · Ctrl+C and Ctrl+V copy a column · Enter applies · Automation is left of the voices · Cmd: A accent, G gate, P probability, H ghost, L legato, S slide, V vibrato, O ornament".to_owned()
        } else {
            "Shift+click or drag to select · Arrows to move · Drag edges to resize · Right-click to remove · Ctrl+wheel to zoom · Home to reset".to_owned()
        }
    })?;
    let controller = &inspector.controller;
    let editor = panels::Editor::Patterns {
        curves: controller.expanded_binding(ui, curves::KEY)?,
    };
    let host = curves::Host {
        subject: (session.nav.objects.pattern()?).map(|id| Subject::Pattern(*id))?,
        message: message.clone(),
        lane: session.pattern_lane.clone(),
        follow: surface.follow,
        sheet: curves::PATTERN,
    };
    let automation = curves::window(ui, session, controller, host)?;
    let layout = panels::layout(ui, session, &inspector, &message, surface.grid, &editor)?
        .window(automation)
        .center_min_width(Length::new(GRID_WIDTH + 1.)?)
        // Keep the notes usable above a panel that is docked at the bottom.
        .center_min_height(Length::new(DOCKED_HEIGHT)?)
        .key("patterns-panels");
    // The toolbar and the status line stay in place while the panels scroll.
    Ok(RegionLayout::new()
        .fixed()
        .top(surface.header)
        .center(panels::viewport(
            layout,
            editor,
            "patterns-viewport",
            inspector.details_open(ui)?,
            inspector.transform.clone(),
        ))
        .bottom(status::line("roll-help", &message.read_only(), &hint)?)
        .key("roll"))
}

pub(in crate::app) fn editor(
    ui: &Runtime,
    session: &Session,
    selected: ReadSignal<Option<PatternId>>,
    message: Signal<String>,
    key: &str,
    inspector: inspector::Inspector,
) -> Result<Element, RuntimeError> {
    let surface = surface(
        ui,
        session,
        selected,
        message,
        key,
        inspector,
        toolbar::Tools::default(),
    )?;
    Ok(RegionLayout::new()
        .fixed()
        .top(surface.header)
        .center(surface.grid)
        .key(format!("{key}-panel")))
}

/// The note grid and everything above it, so a tab can put both where it wants.
struct Surface {
    header: Element,
    grid: Element,
    follow: Signal<bool>,
}

/// Adds the grid's tools to `bar`, which already has those of the tab around it.
fn surface(
    ui: &Runtime,
    session: &Session,
    selected: ReadSignal<Option<PatternId>>,
    message: Signal<String>,
    key: &str,
    inspector: inspector::Inspector,
    bar: toolbar::Tools,
) -> Result<Surface, RuntimeError> {
    let (bar, options) = controls::tools(ui, session, &selected, &message, key, &inspector, bar)?;
    let settings = options.tracker.clone();
    let follow = options.follow.clone();
    let icons = session.nav.icons.clone();
    let prefix = key.to_owned();
    // The numbers of a pattern's note have no place beside the whole song.
    let shown = ReadSignal::combine(
        (
            &options.tracker.enabled.read_only(),
            &options.tracker.song.read_only(),
        ),
        |(tracker, song)| *tracker && *song,
    )?;
    let arranging = key == "embedded-roll";
    let entry = pert_ui::Dynamic::new(settings.enabled.read_only(), move |cx, enabled| {
        if *enabled {
            settings
                .tools(cx, &icons, &prefix, arranging)
                .unwrap_or_else(|e| Label::new(e.to_string()).key("error"))
        } else {
            Row::new(Vec::<Element>::new()).key("closed")
        }
    });
    let header = Column::new([
        bar.build(ui, &format!("{key}-bar"))?,
        entry.key("entry"),
        panels::toolbar(
            properties::panel(session, &selected, &options, &shown, &message, key)?,
            "note-actions",
        ),
    ])
    .gap(0)
    .align(pert_ui::Align::Stretch)
    .key(format!("{key}-tools"));
    let song = if arranging {
        Some(tracker::SongTracker::new(
            session,
            inspector.clone(),
            options.tracker.clone(),
            follow.clone(),
            message.clone(),
        )?)
    } else {
        None
    };
    let panels = inspector.clone();
    let visits = options.tracker.visits.clone();
    let grid = ScrollArea::new(Element::new(
        key,
        Roll {
            inspector,
            cache: None,
            tracker: tracker::Tracker::default(),
            panel: tracker::LanePanel {
                nav: session.nav.clone(),
                tools: session.pattern_panels.clone(),
                lane: session.pattern_lane.clone(),
            },
            tip: pert_ui::DragTooltip::new(ui),
            playhead: None,
            take: Vec::new(),
            options,
            snap: STEP,
            high: HIGH,
            low: LOW,
            lane: false,
            level: None,
            ghosts: vec![],
            hits: Default::default(),
            originals: vec![],
            center: std::cell::Cell::new(None),
            owner: session.owner.clone(),
            selected,
            revision: session.nav.objects.revision(),
            message,
            grid: IntervalGrid::default(),
            bar: Err("Choose a pattern or use Patterns → New bar"),
            drag: None,
            marked: BTreeSet::new(),
            band: None,
            keys: Default::default(),
            audition: session.audition.clone(),
            target: session.instruments.target(),
        },
    ))
    .key(format!("{key}-viewport"));
    let grid = match song {
        None => grid,
        Some(song) => Element::new(
            "roll-or-song",
            tracker::Switch {
                pattern: Some(grid),
                song: Some(
                    ScrollArea::new(Element::new("song-tracker", song)).key("song-viewport"),
                ),
                shown,
                song_shown: false,
                inspector: panels,
                visits,
                seen: 0,
            },
        ),
    };
    Ok(Surface {
        header,
        grid,
        follow,
    })
}
