//! The track list and the inspector around the strips. Both follow the selected strip.
use super::*;
use crate::components::status::Message;
use crate::{
    app::{
        objects::Browser,
        roll::{inspector::Inspector, panels::source::BrowserRow},
    },
    components::panels,
};
use pert_ui::{ToolWindow, component::*};

/// Puts the strips between the tool windows.
pub(super) fn around(
    ui: &Runtime,
    session: &Session,
    status: &crate::console::EditorStatus,
    strips: Element,
) -> Result<Element, RuntimeError> {
    let inspector = Inspector::new(ui, session, ui.signal(false))?;
    let objects = &session.nav.objects;
    let selected = objects.strip()?;
    let center = Element::new(
        "mix-center",
        Follow {
            child: Some(strips),
            previous: selected.get()?,
            master: objects.master_selected()?,
            was_master: objects.master_selected()?.get()?,
            reveal_master: false,
            selected,
            inspector: inspector.clone(),
            headers: session.mixer.headers.read_only(),
            pending: None,
        },
    );
    Ok(
        panels::editor(center, &inspector.controller, &session.nav.icons)
            .window(tracks_window(ui, session, &inspector, status)?)
            .window(inspector.strip_window(ui, session, status)?.expanded(false))
            .key("mixer-panels"),
    )
}

fn tracks_window(
    ui: &Runtime,
    session: &Session,
    inspector: &Inspector,
    status: &crate::console::EditorStatus,
) -> Result<ToolWindow, RuntimeError> {
    const KEY: &str = "track-browser";
    let nav = session.nav.clone();
    let owner = session.owner.clone();
    let status = status.clone();
    let open = inspector.controller.expanded_binding(ui, KEY)?;
    let source = ReadSignal::combine(
        (&open, &nav.objects.revision(), &nav.objects.strip()?),
        |(open, revision, track)| open.then_some((*revision, *track)),
    )?;
    let list = Dynamic::new(source, move |_, state| {
        let Some((_, selected)) = state else {
            return Label::new("").key("closed");
        };
        let snapshot = owner.borrow().core.snapshot();
        let rows: Vec<_> = strips::all(&snapshot)
            .filter_map(|id| row(&snapshot, id).ok())
            .map(|(id, name, source, muted)| {
                let (objects, status) = (nav.objects.clone(), status.clone());
                BrowserRow {
                    transfer: None,
                    help: format!("{name} · {source}{}", if muted { " · Muted" } else { "" }),
                    usage: Some(if muted { "Muted".to_owned() } else { source }),
                    name,
                    selected: *selected == Some(id),
                }
                .build(format!("mixer-{}", id.key()), move || {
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
    .actions(super::returns::removing(session)?)
    .expanded(true))
}

/// A strip's name, what it sounds with and whether it is muted.
fn row(s: &ProjectSnapshot, id: StripId) -> Result<(StripId, String, String, bool), Error> {
    let source = match id {
        StripId::Track(track) => {
            let instrument = strips::track(s, track)?.instrument;
            (s.document().data().instruments.iter())
                .find(|entry| Some(entry.id) == instrument)
                .map_or_else(|| "No instrument".to_owned(), |entry| entry.name.clone())
        }
        StripId::Return(_) => "Return".to_owned(),
    };
    Ok((id, id.metadata(s)?.name.clone(), source, id.mix(s)?.mute))
}

fn select(
    objects: &Browser,
    status: &crate::console::EditorStatus,
    id: StripId,
) -> Result<(), RuntimeError> {
    if objects.strip()?.get()? == Some(id) {
        return Ok(());
    }
    if objects.select(id.object())?.is_none() {
        return status.set(Message::warning(format!("{} removed", id.object().label())));
    }
    Ok(())
}

/// Shows a newly selected strip, wherever it was selected: its strip is scrolled
/// into view, and the inspector opens if its mode says so.
struct Follow {
    child: Option<Element>,
    selected: ReadSignal<Option<StripId>>,
    previous: Option<StripId>,
    master: ReadSignal<bool>,
    was_master: bool,
    reveal_master: bool,
    inspector: Inspector,
    headers: ReadSignal<Vec<Header>>,
    pending: Option<StripId>,
}

impl Component for Follow {
    fn take_children(&mut self) -> Vec<Element> {
        self.child.take().into_iter().collect()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let selected = cx.read(&self.selected)?;
        cx.read(&self.headers)?;
        if self.previous != selected {
            self.previous = selected;
            self.pending = selected;
        }
        let master = cx.read(&self.master)?;
        if self.was_master != master {
            self.was_master = master;
            self.reveal_master = master;
        }
        if self.pending.is_some() || self.reveal_master {
            cx.notifier().request();
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        if std::mem::take(&mut self.reveal_master) {
            self.inspector.master()?;
            let mix = cx.id().clone();
            cx.defer(move |ui| {
                if let Some(strip) = ui.find_descendant(&mix, "select-master")? {
                    let _shown = ui.reveal(&strip)?;
                }
                Ok(())
            })?;
            return Ok(());
        }
        // A new return is selected before its strip exists.
        let headers = self.headers.get()?;
        let Some(id) = (self.pending).filter(|id| headers.iter().any(|h| h.id == *id)) else {
            return Ok(());
        };
        self.pending = None;
        self.inspector.strip(id)?;
        let mix = cx.id().clone();
        cx.defer(move |ui| {
            if let Some(strip) = ui.find_descendant(&mix, &id.key())? {
                let _shown = ui.reveal(&strip)?;
            }
            Ok(())
        })?;
        Ok(())
    }
}

/// Selects its track or return when the strip is pressed or one of its controls takes focus.
pub(super) struct Selecting {
    child: Option<Element>,
    select: Box<dyn Fn() -> Result<(), RuntimeError>>,
}

impl Selecting {
    pub fn mini(
        child: Element,
        objects: &Browser,
        status: &crate::console::EditorStatus,
        id: StripId,
        reveal: &Signal<Option<TrackId>>,
    ) -> Self {
        let (objects, status, reveal) = (objects.clone(), status.clone(), reveal.clone());
        Self {
            child: Some(child),
            select: Box::new(move || {
                select(&objects, &status, id)?;
                if let StripId::Track(track) = id {
                    reveal.set(Some(track))?;
                }
                Ok(())
            }),
        }
    }
    pub fn master(child: Element, objects: &Browser) -> Self {
        let objects = objects.clone();
        Self {
            child: Some(child),
            select: Box::new(move || {
                objects.select(crate::app::objects::Object::Master)?;
                Ok(())
            }),
        }
    }
    pub fn new(
        child: Element,
        objects: &Browser,
        status: &crate::console::EditorStatus,
        id: StripId,
    ) -> Self {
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

/// Both-axis scrolling uses the child's minimum width when placing it.
/// Reserve the complete strip row so its last channel remains inside that box.
struct StripRow;

impl Component for StripRow {
    fn update(&mut self, _: &mut UpdateContext) -> Result<(), RuntimeError> {
        Ok(())
    }

    fn measure_limits(&self, cx: &MeasureContext<'_>) -> Result<SizeLimits, RuntimeError> {
        let row = cx.measure(0, Constraints::new(None, None)?)?;
        Ok(SizeLimits::at_least(Size::new(row.width(), 0.)?))
    }
}

pub(super) fn scroll(content: Element, key: &str) -> Element {
    let row = StripRow.key("strip-row").children([content]);
    ScrollArea::new(row).axes(ScrollAxes::Both).key(key)
}
