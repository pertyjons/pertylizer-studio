//! One pattern editor for Piano Roll and Tracker. Gestures stay local until release.
pub(super) mod articulation;
mod drag;
mod geometry;
mod input;
mod paint;
mod update;
mod view;
use crate::components::status::Message;
use drag::Drag;
use geometry::{hit, note_box, step, tone_at};
pub(super) use view::{editor, view};
mod controls;
pub(super) use controls::snaps;
pub(super) mod inspector;
pub(super) mod panels;
mod properties;
mod selection;
mod take;
mod tracker;
mod transform;
use super::{
    Session, SongOwner,
    keyboard::note_name,
    objects::Object,
    phrase::{self, Bar, HIGH, LOW, STEP, Tone},
    preview::Workspace,
    workspace::Editor,
};
use crate::components::interval::{Geometry, IntervalGrid, Zone};
use pert_ui::{RegionLayout, component::*, prelude::*};
use perty_core::midi::MidiNote;
use perty_project::{
    authoring::{
        operations::{DeleteEntity, MusicalEdit, PatternTarget, ProjectOperation as Op},
        revision::ProjectRevision,
    },
    identity::{NoteId, PatternId},
    notes::{ClipTick, TickSpan},
};
use perty_project::{notes::NoteVelocity, sampling::UnitValue};
use std::collections::BTreeSet;

type Selection = Option<(PatternId, std::rc::Rc<BTreeSet<NoteId>>)>;

const GRID_WIDTH: f32 = 240.;
const GRID_HEIGHT: f32 = TOP + 13. * 5.;
pub(super) const LEFT: f32 = 68.;
pub(super) const TOP: f32 = crate::components::interval::HEADER;

#[derive(PartialEq)]
struct Inputs {
    tracker: bool,
    spacing: Option<TickSpan>,
    column_mode: tracker::ColumnMode,
    hex: bool,
    draft: Option<std::rc::Rc<transform::Draft>>,
    revision: ProjectRevision,
    selected: Option<PatternId>,
    wide: bool,
    poly: bool,
    lane: bool,
    snap: TickSpan,
    ghosts: bool,
    source: Option<PatternId>,
    color: ColorRole,
    opacity: u8,
    reference: Option<perty_project::identity::PlacementId>,
}
struct Roll {
    tracker: tracker::Tracker,
    panel: tracker::LanePanel,
    inspector: inspector::Inspector,
    tip: pert_ui::DragTooltip,
    playhead: Option<ClipTick>,
    /// Keys played over the loop, drawn beside the pattern without changing it.
    take: Vec<super::playback::Part>,
    cache: Option<Inputs>,
    options: controls::Options,
    snap: TickSpan,
    high: MidiNote,
    low: MidiNote,
    lane: bool,
    level: Option<controls::VelocityDrag>,
    ghosts: Vec<Tone>,
    /// The grace notes of ornaments, which are only drawn.
    hits: articulation::ornament::Hits,
    originals: Vec<Tone>,
    center: std::cell::Cell<Option<usize>>,
    owner: SongOwner,
    selected: ReadSignal<Option<PatternId>>,
    revision: ReadSignal<ProjectRevision>,
    message: crate::console::EditorStatus,
    grid: IntervalGrid,
    bar: Result<Bar, &'static str>,
    drag: Option<Drag>,
    marked: BTreeSet<NoteId>,
    band: Option<(Point, Point, Geometry)>,
    audition: std::rc::Rc<super::playback::Controller>,
    target: ReadSignal<Option<perty_project::identity::InstrumentId>>,
    keys: super::keyboard::Gesture,
}
impl Roll {
    fn apply(&self, op: Op) -> Result<(), RuntimeError> {
        let result = self.owner.borrow_mut().apply(op);
        self.message.set(Message::outcome(result))
    }
    fn show_tip(&mut self, cx: &EventContext, at: Option<Point>) -> Result<(), RuntimeError> {
        if let (Some(at), Ok(bar)) = (at, &self.bar) {
            let value = if let Some(drag) = self.level {
                bar.notes
                    .iter()
                    .find(|(id, _)| *id == drag.note)
                    .map(|(_, n)| Tone {
                        velocity: drag.value,
                        ..*n
                    })
            } else {
                self.drag.as_ref().and_then(|d| d.preview)
            };
            if let Some(n) = value {
                let velocity = (n.velocity.as_unit().as_normalized().as_f32() * 127.).round();
                let title = format!(
                    "{}  ·  MIDI {}  ·  Velocity {velocity}",
                    note_name(n.pitch),
                    n.pitch.as_u8()
                );
                let start = perty_project::automation::SongTick::new(n.start.as_u64());
                let bars = perty_project::transport::SongBars::default();
                let detail = super::arrangement::interval(&bars, start, n.length.as_u64());
                return self.tip.show(cx, at, format!("{title}\n{detail}"));
            }
        }
        self.tip.finish(cx);
        Ok(())
    }

    fn submit(&mut self, drag: &Drag) -> Result<(), RuntimeError> {
        if self.owner.borrow().core.snapshot().revision() != drag.revision
            || self.selected.get()? != Some(drag.pattern)
        {
            return self
                .message
                .set("Pattern changed during drag. Try again".into());
        }
        let (Ok(bar), Some(tone)) = (&self.bar, drag.preview) else {
            return self.message.set("Drop inside the bar".into());
        };
        if (drag.original.is_none() || drag.zone != Zone::Body)
            && let Err(reason) = bar.check(tone, drag.original.map(|(id, _)| id))
        {
            return self.message.set(reason.into());
        }
        let pattern = PatternTarget::Existing(drag.pattern);

        match drag.original {
            Some((_, old)) if tone == old => Ok(()),
            Some((_, old)) if drag.zone == Zone::Body => self.translate(
                bar,
                i64::try_from(tone.start.as_u64()).map_err(pert_ui::ApplicationError::new)?
                    - i64::try_from(old.start.as_u64()).map_err(pert_ui::ApplicationError::new)?,
                i16::from(tone.pitch.as_u8()) - i16::from(old.pitch.as_u8()),
            ),
            Some((note, _)) => match bar.replacement(note, tone) {
                Ok(draft) => self.apply(Op::Musical(MusicalEdit::ReplaceNote {
                    pattern,
                    note,
                    draft,
                })),
                Err(error) => self.message.set(Message::error(error)),
            },
            None => self.insert(&[tone], drag.pattern, drag.revision, None),
        }
    }
}

use crate::components::plus_minus::PlusMinus;
use pert_ui::{SemanticRole, Semantics};

impl Component for Roll {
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
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        self.grid.sync(cx)?;
        self.follow_inputs(cx)
    }
    fn measure(&self, _: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        // Tracker scrolls its own rows. Let it fit the viewport so its bottom bar stays visible.
        if self.tracker.enabled {
            return Ok(Size::new(space.width().unwrap_or(560.), 0.)?);
        }
        // Keep all thirteen default pitches reachable at the grid's five-pixel row minimum.
        let lane = if self.lane { controls::LANE } else { 0. };
        Ok(Size::new(
            space.width().unwrap_or(560.),
            GRID_HEIGHT + lane,
        )?)
    }
    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        self.tracker
            .resize(size, pert_ui::ScrollbarMetrics::read(cx.measurement()));
        let body = if size.width() > GRID_WIDTH
            && size.height() > TOP + 48. + if self.lane { controls::LANE } else { 0. }
        {
            Some(Rect::new(
                LEFT,
                TOP,
                size.width() - LEFT,
                size.height() - TOP - if self.lane { controls::LANE } else { 0. },
            )?)
        } else {
            None
        };
        let columns = self.bar.as_ref().map_or(u64::from(phrase::STEPS), |b| {
            b.length.as_u64().div_ceil(STEP.as_u64())
        });
        self.grid.sheet(
            body,
            u32::try_from(columns).map_err(pert_ui::ApplicationError::new)?,
            u32::from(self.high.as_u8() - self.low.as_u8() + 1),
            if self.high == HIGH { 5. } else { 16. },
            u32::from(phrase::STEPS),
        )?;
        if let Some(row) = self.center.take() {
            self.grid.scroll_row(row)?;
        }
        self.tip.arrange(cx, 0, size)
    }
    fn cursor(&self, at: Point) -> Option<CursorIcon> {
        if self.tracker.enabled {
            return None;
        }
        if self.grid.panning() {
            return Some(CursorIcon::Grabbing);
        }
        let g = self.grid.get()?;
        if self.grid.corner_map && g.corner_contains(at) {
            return Some(CursorIcon::Move);
        }
        let zone = if let Some(drag) = &self.drag {
            drag.zone
        } else {
            let (_, tone) = hit(
                self.bar.as_ref().ok()?,
                tone_at(g, at, self.high, TickSpan::new(1))?,
            )?;
            g.zone(at, step(tone.start), step(tone.end()))
        };
        Some(if zone == Zone::Body {
            CursorIcon::Move
        } else {
            CursorIcon::ResizeHorizontal
        })
    }
    fn focusable(&self) -> bool {
        true
    }
    fn input_reset(&mut self) {
        self.tip.reset();
        if self.tracker.pending.is_some() {
            self.audition.release_monitor();
        }
        self.tracker.cancel();
        self.keys.cancel(&self.audition);
        self.level = None;
        self.band = None;
        self.grid.reset_input();
        self.drag = None;
    }
    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.tip.finish(cx);
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }
    fn unmounted(&mut self) {
        self.input_reset();
    }
    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }
    fn deliver_notifications(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.grid.notified(cx)?;
        self.publish_single_note()?;
        self.tell_lane_news()?;
        self.sync_transform()
    }
    fn tab_navigation(
        &mut self,
        cx: &mut EventContext,
        direction: pert_ui::FocusDirection,
        _: KeyTransition,
    ) -> Result<InputOutcome, RuntimeError> {
        if self.tracker.enabled
            && self.bar.is_ok()
            && self.inspector.transform.draft.get()?.is_none()
        {
            self.tracker_tab(cx, direction)
        } else {
            Ok(InputOutcome::Ignored)
        }
    }

    fn text_key_event(
        &mut self,
        cx: &mut EventContext,
        input: pert_ui::CommandKeyInput,
        transition: KeyTransition,
        keyboard: &KeyboardState,
    ) -> Result<pert_ui::TextKeyOutcome, RuntimeError> {
        use pert_ui::TextKeyOutcome;
        let modifiers = keyboard.modifiers();
        if modifiers.alt || !(self.tracker.enabled || modifiers.primary()) {
            return Ok(TextKeyOutcome::NotAnEditor);
        }
        match PlusMinus::read(input, transition, modifiers.primary()) {
            PlusMinus::Step(code) => {
                let outcome = self.grid_key(cx, KeyEvent { code, transition }, keyboard)?;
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
    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.grid_key(cx, event, keyboard)
    }
    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer_gesture(cx, event)
    }
    fn inspect(&self) -> ComponentDetails {
        let name = if self.tracker.enabled {
            "Tracker"
        } else {
            "Piano Roll"
        };
        let mut details = ComponentDetails {
            semantics: Some(Semantics::new(SemanticRole::Table).name(name)),
            ..Default::default()
        };
        if self.tracker.enabled
            && let Ok(bar) = &self.bar
        {
            let state = self.inspect_tracker(bar);
            details.properties.insert("tracker".into(), state);
        }
        details
            .properties
            .insert("take".into(), self.inspect_take());
        details
    }

    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.paint_roll(p)
    }
}
