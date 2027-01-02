//! A bar-aligned view of bound instrument tracks and native pattern references.
mod input;
mod inspect;
mod paint;
mod update;
mod view;
pub(super) use view::view;
mod bars;
mod changes;
mod drag;
mod drop;
pub(in crate::app) mod edit;
mod looping;
mod marks;
pub(in crate::app) mod meter;
pub(in crate::app) mod sections;
pub(in crate::app) mod tempo;
use super::{
    Session, SongOwner,
    objects::{Browser, Object},
    phrase::{BAR, Bar, HIGH, LOW},
    preview::Workspace,
    roll,
    workspace::Editor,
};
use crate::components::interval::IntervalGrid;
use crate::components::status::Message;
pub(super) use bars::{cells, column, interval, label, number, time};
pub(super) use changes::{Change, changed, find as find_change, typed};
pub(super) use drag::relocated;
pub(crate) use edit::lab;
#[cfg(test)]
pub(super) use edit::place_link;
use edit::{Mode, Slot};
pub(super) use edit::{track_name, tracks};
use pert_ui::{RegionLayout, component::*, prelude::*};
use perty_project::{
    authoring::{
        operations::{DeleteEntity, ProjectOperation as Op},
        revision::{ProjectRevision, ProjectSnapshot},
    },
    automation::SongTick,
    identity::{PatternId, PlacementId, SectionId, TrackId},
    notes::TickSpan,
    timeline::{LoopMode, PatternPlacement, Placement},
    transport::{MeterChange, Section, SongBars, TempoChange, TransportLoop},
};
use std::collections::BTreeMap;
use std::collections::BTreeSet;

const COLUMNS: u32 = 4;
const ROWS: u8 = 4;

const TRACK_HEIGHT: f32 = 36.;
/// The least height. It shows a whole track and a part of the next, which can be scrolled to.
pub(super) const TIMELINE_HEIGHT: f32 = TOP + 1.4 * TRACK_HEIGHT;
pub(super) const TIMELINE_WIDTH: f32 = LEFT + 240.;
pub(super) const LEFT: f32 = 145.;
pub(super) const TOP: f32 = crate::components::interval::HEADER + looping::STRIP + sections::STRIP;

struct RowData {
    instrument: Option<perty_project::identity::InstrumentId>,
    mix: perty_project::document::TrackPerformanceMix,
    id: TrackId,
    name: String,
    color: Color,
    cells: Vec<Clip>,
}
impl RowData {
    fn mute(y: f32) -> Result<Rect, pert_ui::GeometryError> {
        Rect::new(LEFT - 30., y + 2., 24., 19.)
    }
    fn volume(y: f32, h: f32) -> Result<Rect, pert_ui::GeometryError> {
        Rect::new(8., y + h - 14., LEFT - 16., 12.)
    }
}
struct Clip {
    placement: PatternPlacement,
    name: String,
    length: TickSpan,
    bar: Option<std::rc::Rc<Bar>>,
    shared: bool,
}
impl Clip {
    /// The pattern, then only what differs from a plain, unshared clip.
    fn label(&self) -> String {
        let p = &self.placement;
        let mut label = format!("P{} · {}", p.pattern.as_u64(), self.name);
        if self.shared {
            label.push_str(" · linked");
        }
        match p.loop_mode {
            LoopMode::Clip => {}
            LoopMode::Repeat => label.push_str(" · repeat"),
        }
        let transpose = p.transpose.as_semitones();
        if transpose != perty_core::units::Semitones::ZERO {
            label.push_str(&format!(" · {:+} st", transpose.as_f32()));
        }
        let gain = p.gain.as_gain();
        if gain != perty_core::units::Gain::UNITY {
            label.push_str(&format!(" · {:.2}×", gain.as_f32()));
        }
        if self.bar.is_none() {
            label.push_str(" · view only");
        }
        label
    }
    fn active(&self, at: TickSpan) -> bool {
        at.as_u64()
            .checked_sub(self.placement.start.as_u64())
            .is_some_and(|delta| delta < self.length.as_u64())
    }
    fn left(&self) -> f64 {
        column(self.placement.start.as_u64())
    }
    fn right(&self) -> f64 {
        self.left() + column(self.length.as_u64())
    }
}
#[derive(PartialEq)]
struct Page {
    revision: ProjectRevision,
    start: i32,
    offset: usize,
    selected: Option<PlacementId>,
}

pub(in crate::app) struct Timeline {
    jump: std::cell::Cell<Option<PlacementId>>,
    /// The row to scroll to once the grid has the rows of the document.
    row: std::cell::Cell<Option<usize>>,
    /// The start of a section to scroll to, as a column.
    reveal_part: std::cell::Cell<Option<f64>>,
    inspector: roll::inspector::Inspector,
    follow_clip: pert_ui::Mailbox<(PlacementId, PlacementId, PatternId, ProjectRevision)>,
    out_of_range: bool,
    audition: std::rc::Rc<super::playback::Controller>,
    follow: Signal<bool>,
    patterns: Signal<bool>,
    owner: SongOwner,
    browser: Browser,
    selected: ReadSignal<Option<PlacementId>>,
    source: ReadSignal<Option<PatternId>>,
    message: crate::console::EditorStatus,
    copy: ReadSignal<bool>,
    position: ReadSignal<Option<SongTick>>,
    playhead: Option<TickSpan>,
    start: ReadSignal<i32>,
    nav: super::workspace::Navigation,
    clicks: pert_ui::ClickCounter,

    marked: BTreeSet<PlacementId>,
    /// The track that the toolbar's bin removes. Its name is marked.
    chosen: Option<TrackId>,
    /// The selected clips that other editors were told of, or told the timeline.
    shared: BTreeSet<PlacementId>,
    tip: pert_ui::DragTooltip,
    drag: Option<drag::Drag>,
    drop_preview: drop::Preview,
    sections: sections::Sections,
    /// The sections of the song, and the one that Inspector shows.
    parts: Vec<Section>,
    part: Option<SectionId>,
    chosen_part: ReadSignal<Option<SectionId>>,
    part_drag: Option<sections::Drag>,
    looping: looping::Actions,
    around: Option<TransportLoop>,
    loop_drag: Option<looping::Drag>,
    bars: SongBars,
    meter: changes::Row<MeterChange>,
    tempo: changes::Row<TempoChange>,
    columns: u32,
    offset: ReadSignal<usize>,
    reveal_track: Signal<Option<TrackId>>,
    grid: IntervalGrid,
    page: Option<Page>,
    rows: Vec<RowData>,
}

impl Timeline {
    fn choose(&self, slot: Slot, clip: Option<&Clip>) -> Result<bool, RuntimeError> {
        if self.page.as_ref().map(|page| page.revision)
            != Some(self.owner.borrow().core.snapshot().revision())
        {
            self.message.set("Timeline changed. Select again".into())?;
            return Ok(false);
        }
        let (id, source) = match clip {
            Some(c) => (c.placement.id, Some(c.placement.pattern)),
            None => {
                let Some(source) = self.source.get()? else {
                    self.message.set("Create a bar in Patterns first".into())?;
                    return Ok(false);
                };
                let mode = if self.copy.get()? {
                    Mode::Copy
                } else {
                    Mode::Link
                };
                match edit::place(&mut self.owner.borrow_mut(), slot, source, mode) {
                    Ok(id) => (id, None),
                    Err(e) => {
                        self.message.set(Message::error(e))?;
                        return Ok(false);
                    }
                }
            }
        };
        if !self.select_placement(id, source, source.is_none() && self.copy.get()?)? {
            return Ok(false);
        }
        if clip.is_none() {
            self.inspector.clip(id)?;
        }
        Ok(true)
    }

    fn select_placement(
        &self,
        id: PlacementId,
        source: Option<PatternId>,
        copied: bool,
    ) -> Result<bool, RuntimeError> {
        if self.browser.select(Object::Placement(id))?.is_none() {
            self.message.set("Placement unavailable".into())?;
            return Ok(false);
        }
        if let Some(pattern) = source
            && self.browser.select(Object::Pattern(pattern))?.is_none()
        {
            self.message.set("Pattern unavailable".into())?;
            return Ok(false);
        }
        self.message.set(if copied {
            Message::info("Independent copy placed. Click the new clip to edit its notes")
        } else {
            self.missing(|clip| clip.id == id)
        })?;
        Ok(true)
    }

    /// What the chosen clips lack, so that the arrangement cannot play.
    fn missing(&self, chosen: impl Fn(&PatternPlacement) -> bool) -> Message {
        let snapshot = self.owner.borrow().core.snapshot();
        Message::warning(super::curves::bindings::missing(&snapshot, chosen))
    }
}

impl Timeline {
    /// Whether the chosen section, meter or tempo has been removed, also by undo.
    fn lost_mark(&self) -> bool {
        (self.part).is_some_and(|id| !self.parts.iter().any(|section| section.id == id))
            || self.meter.lost()
            || self.tempo.lost()
    }

    /// The height of the meter and the tempo together.
    fn changes_height(&self) -> f32 {
        self.meter.height() + self.tempo.height()
    }

    /// Tells other editors which clips are selected.
    fn share(&mut self) -> Result<(), RuntimeError> {
        if self.marked != self.shared {
            self.shared.clone_from(&self.marked);
            self.inspector.clips.set(self.marked.clone())?;
        }
        Ok(())
    }
}

impl Component for Timeline {
    fn take_children(&mut self) -> Vec<Element> {
        vec![self.tip.panel()]
    }
    fn child_surface(&self, key: &str) -> Option<SurfaceKind> {
        (key == "drag-tip").then_some(SurfaceKind::Tooltip)
    }
    fn child_visible(&self, _: &str) -> bool {
        self.tip.is_visible()
    }
    fn dismiss_surface(
        &mut self,
        cx: &mut EventContext,
        why: SurfaceDismissal,
    ) -> Result<(), RuntimeError> {
        if why == SurfaceDismissal::Escape {
            self.cancel_input(cx);
        } else {
            self.tip.dismiss(cx);
        }
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.grid.notified(cx)?;
        if let Some(track) = self.reveal_track.get()? {
            // A link chose the track. The mini mixer only scrolls to it.
            if self.chosen == Some(track) {
                self.inspector.track(&self.browser, track)?;
            }
            self.reveal_track.set(None)?;
        }
        if let Some(id) = self.browser.jump.get()? {
            self.follow.set(false)?;
            self.patterns.set(false)?;
            self.inspector.clip(id)?;
            self.browser.jump.set(None)?;
        }
        if self.sections.reveal.get()?.is_some() {
            self.sections.reveal.set(None)?;
            // The keys of a section are the timeline's, also after a choice in the list.
            cx.request_focus();
        }
        if self.lost_mark() {
            self.inspector.leave_mark()?;
        }
        self.share()
    }
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.grid.sync(cx)?;
        let clips = cx.read_paint(&self.inspector.clips.read_only())?;
        if clips != self.shared {
            self.marked.clone_from(&clips);
            self.shared = clips;
        }
        self.follow_inputs(cx)?;
        if self.marked != self.shared || self.lost_mark() {
            cx.notifier().request();
        }
        Ok(())
    }
    fn measure(&self, _: &MeasureContext<'_>, _: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(560., 210.)?)
    }
    fn measure_limits(&self, _: &MeasureContext<'_>) -> Result<pert_ui::SizeLimits, RuntimeError> {
        let least = Size::new(0., TIMELINE_HEIGHT + self.changes_height())?;
        Ok(pert_ui::SizeLimits::at_least(least))
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let top = TOP + self.changes_height();
        let body = if size.width() >= TIMELINE_WIDTH && size.height() >= top + TRACK_HEIGHT {
            Some(Rect::new(
                LEFT,
                top,
                size.width() - LEFT,
                size.height() - top,
            )?)
        } else {
            None
        };
        let count = u32::try_from(self.rows.len()).map_err(pert_ui::ApplicationError::new)?;
        self.grid.sheet(
            body,
            self.columns,
            count,
            body.map_or(TRACK_HEIGHT, |r| {
                (r.height() / f32::from(ROWS)).max(TRACK_HEIGHT)
            }),
            COLUMNS,
        )?;
        if body.is_some()
            && let Some(row) = self.row.take()
        {
            self.grid.scroll_row(row)?;
        }
        if body.is_some()
            && let Some(id) = self.jump.take()
        {
            for (row, track) in self.rows.iter().enumerate() {
                if let Some(clip) = track.cells.iter().find(|c| c.placement.id == id) {
                    self.grid.scroll_row(row)?;
                    self.grid.reveal(clip.left())?;
                    break;
                }
            }
        }
        if body.is_some()
            && let Some(start) = self.reveal_part.take()
        {
            self.grid.reveal(start)?;
        }
        self.tip.arrange(cx, 0, size)
    }
    fn focusable(&self) -> bool {
        true
    }
    fn input_reset(&mut self) {
        self.tip.reset();
        self.drag = None;
        self.part_drag = None;
        self.loop_drag = None;
        self.meter.reset();
        self.tempo.reset();
        self.drop_preview = drop::Preview::Idle;
        self.clicks.reset();
        self.grid.reset_input();
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.tip.finish(cx);
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }
    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }
    fn cursor(&self, at: Point) -> Option<CursorIcon> {
        let cursor = (self.section_cursor(at))
            .or_else(|| self.loop_cursor(at))
            .or_else(|| self.change_cursor::<MeterChange>(at))
            .or_else(|| self.change_cursor::<TempoChange>(at));
        if cursor.is_some() {
            return cursor;
        }
        if let Some(g) = self.grid.get()
            && let Some((_, row)) = g.cell(at)
            && let Some(c) = self
                .rows
                .get(row as usize)?
                .cells
                .iter()
                .rev()
                .find(|c| g.x(c.left()) <= at.x() && at.x() < g.x(c.right()))
        {
            return Some(
                if g.zone(at, c.left(), c.right()) == crate::components::interval::Zone::End {
                    CursorIcon::ResizeHorizontal
                } else {
                    CursorIcon::Move
                },
            );
        }
        self.grid.panning().then_some(CursorIcon::Grabbing)
    }
    fn text_key_event(
        &mut self,
        cx: &mut EventContext,
        input: pert_ui::CommandKeyInput,
        transition: KeyTransition,
        keyboard: &KeyboardState,
    ) -> Result<pert_ui::TextKeyOutcome, RuntimeError> {
        use crate::components::plus_minus::PlusMinus;
        use pert_ui::TextKeyOutcome;
        let modifiers = keyboard.modifiers();
        if modifiers.alt || !modifiers.primary() {
            return Ok(TextKeyOutcome::NotAnEditor);
        }
        match PlusMinus::read(input, transition, modifiers.primary()) {
            PlusMinus::Step(code) => {
                let outcome = self.timeline_key(cx, KeyEvent { code, transition }, keyboard)?;
                Ok(if outcome == InputOutcome::Handled {
                    TextKeyOutcome::Handled
                } else {
                    TextKeyOutcome::NotAnEditor
                })
            }
            PlusMinus::Misplaced => Ok(TextKeyOutcome::Handled),
            PlusMinus::Other => Ok(TextKeyOutcome::NotAnEditor),
        }
    }
    fn inspect(&self) -> ComponentDetails {
        self.inspect_timeline()
    }
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        if event.requests_context_menu(keyboard.modifiers()) {
            if self.change_menu::<MeterChange>(cx, None)?
                || self.change_menu::<TempoChange>(cx, None)?
            {
                return Ok(InputOutcome::Handled);
            }
            // Only a section has another menu.
            return Ok(if self.part.is_some() {
                InputOutcome::Ignored
            } else {
                InputOutcome::Handled
            });
        }
        let outcome = self.timeline_key(cx, event, keyboard)?;
        self.share()?;
        Ok(outcome)
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        let outcome = self.pointer_gesture(cx, event)?;
        self.share()?;
        Ok(outcome)
    }
    fn drag_event(
        &mut self,
        cx: &mut EventContext,
        event: &DragEvent<'_>,
    ) -> Result<DropResponse, RuntimeError> {
        let outcome = self.browser_drag(cx, event)?;
        self.share()?;
        Ok(outcome)
    }
    fn paint_foreground(&self, p: &mut Painter) -> Result<(), DrawError> {
        if let drop::Preview::Target(rect) = self.drop_preview {
            p.stroke_shape(
                rect,
                pert_ui::Shape::RECTANGLE,
                Length::new(p.metric(pert_ui::MetricRole::FocusWidth))?,
                p.color(ColorRole::Primary),
            )?;
        }
        Ok(())
    }
    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.paint_timeline(p)
    }
}

#[cfg(test)]
mod tests;
