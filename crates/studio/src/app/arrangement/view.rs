//! The arrangement workspace around the timeline.
mod source;
mod tools;
use super::*;
use crate::{app::curves, components::status};
use std::rc::Rc;

/// What the tools and the timeline both change.
struct Shared {
    message: crate::console::EditorStatus,
    copy: Signal<bool>,
    start: Signal<i32>,
    offset: Signal<usize>,
    reveal_track: Signal<Option<TrackId>>,
    follow: Signal<bool>,
    patterns: Signal<bool>,
    looping: looping::Actions,
    sections: sections::Sections,
    meter: changes::Actions<MeterChange>,
    tempo: changes::Actions<TempoChange>,
}

pub(in crate::app) fn view(ui: &Runtime, session: &Session) -> Result<Element, RuntimeError> {
    let inspector = roll::inspector::Inspector::new(ui, session, ui.signal(false))?;
    let message = session.owner.borrow().editor_status(ui);
    let follow = ui.signal(false);
    let marks = marks::Marks {
        owner: session.owner.clone(),
        inspector: inspector.clone(),
        message: message.clone(),
        root: session.nav.root.clone(),
    };
    let shared = Shared {
        looping: looping::Actions {
            marks: marks.clone(),
            opener: Rc::default(),
        },
        meter: changes::Actions::new(ui, &marks),
        tempo: changes::Actions::new(ui, &marks),
        sections: sections::Sections {
            marks,
            audition: session.audition.clone(),
            follow: follow.clone(),
            reveal: ui.signal(None),
        },
        message,
        copy: ui.signal(false),
        start: ui.signal(0),
        offset: ui.signal(0),
        reveal_track: session.nav.objects.reveal.clone(),
        follow,
        patterns: inspector.follow_clips.clone(),
    };
    let (grid, curve_grid) = IntervalGrid::pair();
    let source = session.nav.objects.pattern()?;
    let header = tools::header(ui, session, &shared, grid.observer(), &source, &inspector)?;
    let menu = shared.sections.menu();
    let timeline = timeline(ui, session, &shared, grid, &source, &inspector)?;
    let timeline = pert_ui::ContextMenu::new(ui, Element::new("timeline", timeline), menu)?;
    let timeline = Element::new("timeline-menu", timeline);
    let timeline = pert_ui::ContextMenu::new(ui, timeline, tempo::menu(&shared.tempo))?;
    (shared.tempo.opener).get_or_init(|| timeline.controller());
    let timeline = Element::new("tempo-menu", timeline);
    let timeline = pert_ui::ContextMenu::new(ui, timeline, meter::menu(&shared.meter))?;
    (shared.meter.opener).get_or_init(|| timeline.controller());
    let timeline = Element::new("meter-menu", timeline);
    let timeline = pert_ui::ContextMenu::new(ui, timeline, shared.looping.menu())?;
    (shared.looping.opener).get_or_init(|| timeline.controller());
    let list = shared.sections.window(ui, session)?;
    let message = shared.message;
    let controller = &inspector.controller;
    let roll_key = "piano-roll-panel";
    let mini = controller.expanded_binding(ui, crate::app::mixer::mini::KEY)?;
    let mixer =
        crate::app::mixer::mini::window(session, mini.clone(), shared.reveal_track.clone())?;
    let editor = roll::panels::Editor::Arrangement {
        mini,
        changes: ReadSignal::combine(
            (
                &shared.meter.shown.read_only(),
                &shared.tempo.shown.read_only(),
            ),
            |(meter, tempo)| {
                let height = |shown: &bool, row| if *shown { row } else { 0. };
                height(meter, MeterChange::ROW) + height(tempo, TempoChange::ROW)
            },
        )?,
        roll: controller.expanded_binding(ui, roll_key)?,
        curves: controller.expanded_binding(ui, curves::KEY)?,
    };
    let host = curves::Host {
        subject: inspector.subject(&session.nav.objects)?,
        message: message.clone(),
        lane: ui.signal(None),
        follow: shared.follow.clone(),
        sheet: curves::SONG,
        grid: curve_grid,
    };
    let automation = curves::window(ui, session, controller, host)?;
    let panels = roll::panels::layout(
        ui,
        session,
        &inspector,
        &message,
        Element::new("loop-menu", timeline),
        &editor,
        [list],
    )?
    .center_min_width(Length::new(TIMELINE_WIDTH)?)
    .center_min_height(Length::new(TIMELINE_HEIGHT)?)
    .edge(pert_ui::ToolEdge::Bottom, pert_ui::EdgeMode::Stripe)
    .window(
        pert_ui::ToolWindow::new(
            roll_key,
            "Piano Roll",
            roll::editor(
                ui,
                session,
                source,
                message.clone(),
                "embedded-roll",
                inspector.clone(),
            )?,
        )
        .edge(pert_ui::ToolEdge::Bottom)
        .icon(session.nav.icons.piano_roll.clone())
        .expanded(true)
        .extent(Length::new(266.)?)
        .maximizable(true)
        .movable(false),
    )
    .window(automation)
    .window(mixer);
    let hint = status::fixed(
        ui,
        "Click an empty bar to place the source pattern · Drag clips to move · Drag edges to resize · Ctrl+wheel to zoom",
    );
    // The toolbar and the status line stay in place while the panels scroll.
    Ok(RegionLayout::new()
        .fixed()
        .top(header)
        .center(roll::panels::viewport(
            panels.key("arrangement-panels"),
            editor,
            "arrangement-viewport",
            inspector.details_open(ui)?,
            &inspector,
        ))
        .bottom(status::line(
            "placement-status",
            &message.read_only(),
            &hint,
            session.nav.places(),
        )?)
        .key("arrange"))
}

fn timeline(
    ui: &Runtime,
    session: &Session,
    shared: &Shared,
    grid: IntervalGrid,
    source: &ReadSignal<Option<PatternId>>,
    inspector: &roll::inspector::Inspector,
) -> Result<Timeline, RuntimeError> {
    let nav = &session.nav;
    let navigator = nav.objects.clone();
    let enabled = shared.patterns.clone();
    let current = session.audition.position();
    let follow_clip = ui.mailbox(
        pert_ui::Capacity::new(1)?,
        move |ui, (previous, id, pattern, revision)| {
            // A queued follow request can predate the drag.
            if !ui.drag_active()
                && enabled.get()?
                && current.get()?.is_some()
                && navigator.revision().get()? == revision
                && navigator.current(Workspace::Arrangement)? == Some(Object::Placement(previous))
                && navigator.select(Object::Placement(id))?.is_some()
            {
                navigator.select(Object::Pattern(pattern))?;
            }
            Ok(())
        },
    )?;
    Ok(Timeline {
        inspector: inspector.clone(),
        jump: std::cell::Cell::new(None),
        row: std::cell::Cell::new(None),
        reveal_part: std::cell::Cell::new(None),
        follow_clip,
        out_of_range: false,
        owner: session.owner.clone(),
        browser: nav.objects.clone(),
        selected: nav.objects.placement()?,
        source: source.clone(),
        message: shared.message.clone(),
        copy: shared.copy.read_only(),
        audition: session.audition.clone(),
        follow: shared.follow.clone(),
        patterns: shared.patterns.clone(),
        position: session.audition.position(),
        playhead: None,
        start: shared.start.read_only(),
        offset: shared.offset.read_only(),
        reveal_track: shared.reveal_track.clone(),
        grid,
        nav: nav.clone(),
        clicks: pert_ui::ClickCounter::new(),

        marked: BTreeSet::new(),
        chosen: None,
        shared: BTreeSet::new(),
        tip: pert_ui::DragTooltip::new(ui),
        drag: None,
        drop_preview: drop::Preview::Idle,
        sections: shared.sections.clone(),
        parts: Vec::new(),
        part: None,
        chosen_part: inspector.section_signal()?,
        part_drag: None,
        looping: shared.looping.clone(),
        around: None,
        loop_drag: None,
        bars: SongBars::default(),
        meter: changes::Row::new(shared.meter.clone())?,
        tempo: changes::Row::new(shared.tempo.clone())?,
        columns: 16,
        page: None,
        rows: Vec::new(),
    })
}
