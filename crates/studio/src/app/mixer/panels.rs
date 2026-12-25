//! The track list and the inspector around the strips. Both follow the selected track.
use super::*;
use crate::{
    app::{
        objects::{Browser, Object},
        roll::{inspector::Inspector, panels::source::BrowserRow},
    },
    components::panels,
};
use pert_ui::{ToolWindow, component::*};

/// Puts the strips between the tool windows.
pub(super) fn around(
    ui: &Runtime,
    session: &Session,
    status: &Signal<String>,
    strips: Element,
) -> Result<Element, RuntimeError> {
    let inspector = Inspector::new(ui, ui.signal(false))?;
    let objects = &session.nav.objects;
    let selected = objects.track()?;
    let center = Element::new(
        "mix-center",
        Follow {
            child: Some(strips),
            previous: selected.get()?,
            selected,
            inspector: inspector.clone(),
            pending: None,
        },
    );
    Ok(panels::editor(center, &inspector.controller)
        .window(tracks_window(ui, session, &inspector, status)?)
        .window(inspector.track_window(ui, session, status)?.expanded(false))
        .key("mixer-panels"))
}

fn tracks_window(
    ui: &Runtime,
    session: &Session,
    inspector: &Inspector,
    status: &Signal<String>,
) -> Result<ToolWindow, RuntimeError> {
    const KEY: &str = "track-browser";
    let nav = session.nav.clone();
    let owner = session.owner.clone();
    let status = status.clone();
    let open = inspector.controller.expanded_binding(ui, KEY)?;
    let source = ReadSignal::combine(
        (&open, &nav.objects.revision(), &nav.objects.track()?),
        |(open, revision, track)| open.then_some((*revision, *track)),
    )?;
    let list = Dynamic::new(source, move |_, state| {
        let Some((_, selected)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let instruments = &snapshot.document().data().instruments;
        let rows: Vec<_> = tracks(&snapshot)
            .map(|t| {
                let id = t.id;
                let instrument = (t.instrument)
                    .and_then(|id| instruments.iter().find(|entry| entry.id == id))
                    .map_or("No instrument", |entry| entry.name.as_str());
                let muted = if t.mix.mute { " · Muted" } else { "" };
                let name = t.metadata.name.clone();
                let (objects, status) = (nav.objects.clone(), status.clone());
                BrowserRow {
                    transfer: None,
                    help: format!("{name} · {instrument}{muted}"),
                    usage: Some(if t.mix.mute {
                        "Muted".to_owned()
                    } else {
                        instrument.to_owned()
                    }),
                    name,
                    selected: *selected == Some(id),
                }
                .build(format!("mixer-track-{}", id.as_u64()), move || {
                    select(&objects, &status, id)
                })
            })
            .collect();
        if rows.is_empty() {
            return Label::new("Add an instrument track in Arrangement.").key("empty");
        }
        Column::new(rows).gap(1).align(Align::Stretch).key("tracks")
    });
    Ok(panels::browser(
        KEY,
        "Tracks",
        ScrollArea::new(list.key("track-list")).key("track-scroll"),
        session.nav.icons.mixer.clone(),
    )
    .expanded(true))
}

fn select(objects: &Browser, status: &Signal<String>, id: TrackId) -> Result<(), RuntimeError> {
    if objects.track()?.get()? == Some(id) {
        return Ok(());
    }
    if objects.select(Object::Track(id))?.is_none() {
        return status.set("Track removed".into());
    }
    Ok(())
}

/// Shows a newly selected track, wherever it was selected: its strip is scrolled
/// into view, and the inspector opens if its mode says so.
struct Follow {
    child: Option<Element>,
    selected: ReadSignal<Option<TrackId>>,
    previous: Option<TrackId>,
    inspector: Inspector,
    pending: Option<TrackId>,
}

impl Component for Follow {
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let selected = cx.read(&self.selected)?;
        if self.previous != selected {
            self.previous = selected;
            self.pending = selected;
            cx.notifier().request();
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        let Some(id) = self.pending.take() else {
            return Ok(());
        };
        self.inspector.track(id)?;
        let mix = cx.id().clone();
        cx.defer(move |ui| {
            if let Some(strip) = ui.find_descendant(&mix, &strip_key(id))? {
                let _shown = ui.reveal(&strip)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// Selects its track when the strip is pressed or one of its controls takes focus.
pub(super) struct Selecting {
    child: Option<Element>,
    select: Box<dyn Fn() -> Result<(), RuntimeError>>,
}

impl Selecting {
    pub fn new(child: Element, objects: &Browser, status: &Signal<String>, id: TrackId) -> Self {
        let (objects, status) = (objects.clone(), status.clone());
        Self {
            child: Some(child),
            select: Box::new(move || select(&objects, &status, id)),
        }
    }
}

impl Component for Selecting {
    fn reconcile(&mut self, next: Self) -> Option<Invalidation> {
        self.select = next.select;
        None
    }
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }
    fn pointer_input(
        &mut self,
        _: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.kind() == PointerKind::Press(PointerButton::Primary) {
            (self.select)()?;
            return Ok(InputOutcome::Handled);
        }
        Ok(InputOutcome::Ignored)
    }
    fn focus_within_changed(
        &mut self,
        _: &mut EventContext,
        within: bool,
    ) -> Result<(), RuntimeError> {
        if within {
            (self.select)()?;
        }
        Ok(())
    }
}
