//! The Tracker over every instrument track of the arrangement, on song time.
//!
//! A pattern's notes are shown wherever a clip plays them. The plan holds the clips and
//! their columns, and only the passes in view are read.
mod curves;
mod edit;
mod input;
mod inspect;
mod keys;
mod layout;
mod paint;
mod plan;
mod select;
mod switch;
use super::*;
use crate::app::workspace::Navigation;
use crate::components::plus_minus::PlusMinus;
use crate::components::status::Message;
use pert_ui::{Orientation, ScrollbarGeometry, ScrollbarGrab, ScrollbarMetrics};
use perty_project::{
    authoring::operations::AtomicEdit,
    automation::SongTick,
    identity::{PlacementId, TrackId},
};
use plan::{Clip, Occurrence, Plan, Slot, Window};
use std::cell::Cell;
pub(in crate::app::roll) use switch::Switch;

/// The names of the tracks, and those of the columns.
const HEADS: usize = 2;
const TOP: f32 = HEADS as f32 * ROW;
/// The column with the names of the clips.
const CLIPS: f32 = 124.;

/// A column by what it shows, which stays when other tracks come and go.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    track: TrackId,
    lane: usize,
    voice: Option<usize>,
    curve: Option<perty_project::identity::AutomationLaneId>,
}

#[derive(PartialEq)]
struct Seen {
    revision: ProjectRevision,
    spacing: Option<TickSpan>,
    compact: bool,
    hex: bool,
    /// The clip that keys write in. There is none with several selected.
    armed: Option<PlacementId>,
    /// The pattern that the panels beside Tracker are about.
    pattern: Option<PatternId>,
    draft: Option<std::rc::Rc<transform::Draft>>,
}

pub(in crate::app::roll) struct SongTracker {
    owner: SongOwner,
    revision: ReadSignal<ProjectRevision>,
    settings: Settings,
    follow: Signal<bool>,
    message: crate::console::EditorStatus,
    nav: Navigation,
    inspector: inspector::Inspector,
    position: ReadSignal<Option<SongTick>>,
    /// The clip that the arrangement has selected.
    armed: ReadSignal<Option<PlacementId>>,
    pattern: ReadSignal<Option<PatternId>>,
    visits: u32,
    seen: Option<Seen>,
    plan: Option<Plan>,
    curves: curves::Interaction,
    playing: Option<usize>,
    following: bool,
    /// Bars and beats can be counted, since the whole song is in 4/4.
    meter: bool,
    cursor: SongTick,
    place: Option<Place>,
    field: usize,
    first: usize,
    left: usize,
    size: Cell<Option<(Size, ScrollbarMetrics)>>,
    grab: Option<(ScrollbarGrab, usize)>,
    /// Where Shift was held, for a block to the cursor.
    origin: Option<(SongTick, Option<Place>)>,
    /// The notes in the block. They are marked wherever a clip plays them.
    marked: BTreeSet<(PatternId, NoteId)>,
    /// The marks are not those of the block: the notes were selected in another panel, or
    /// left for a clip. Keys change nothing until the cursor selects again.
    foreign: bool,
    /// A cell in the block has several notes. No panel gets them, since it shows none.
    several: bool,
    /// The marks have changed, and the panels do not know it yet.
    unsent: bool,
    curve_error: Option<Message>,
    /// The note that the cursor is on, which it follows to another voice.
    focus: Option<(PatternId, NoteId)>,
    digits: String,
    chosen: Option<commands::Code>,
    held: Option<keys::Held>,
    keys: crate::app::keyboard::Gesture,
    audition: std::rc::Rc<crate::app::playback::Controller>,
    /// What the keys sound with.
    instrument: ReadSignal<Option<perty_project::identity::InstrumentId>>,
}

impl SongTracker {
    pub fn new(
        session: &Session,
        inspector: inspector::Inspector,
        settings: Settings,
        follow: Signal<bool>,
        message: crate::console::EditorStatus,
    ) -> Result<Self, RuntimeError> {
        Ok(Self {
            owner: session.owner.clone(),
            revision: session.nav.objects.revision(),
            settings,
            follow,
            message,
            nav: session.nav.clone(),
            inspector,
            position: session.audition.position(),
            armed: session.nav.objects.placement()?,
            pattern: session.nav.objects.pattern()?,
            visits: 0,
            seen: None,
            plan: None,
            curves: Default::default(),
            playing: None,
            following: false,
            meter: true,
            cursor: SongTick::new(0),
            place: None,
            field: 0,
            first: 0,
            left: 0,
            size: Cell::new(None),
            grab: None,
            origin: None,
            marked: BTreeSet::new(),
            foreign: false,
            several: false,
            unsent: false,
            curve_error: None,
            focus: None,
            digits: String::new(),
            chosen: None,
            held: None,
            keys: Default::default(),
            audition: session.audition.clone(),
            instrument: session.instruments.target(),
        })
    }
}

impl Component for SongTracker {
    fn update(&mut self, cx: &mut UpdateContext) -> Result<(), RuntimeError> {
        let armed = cx.read(&self.armed)?;
        let clips = cx.read(&self.inspector.clips.read_only())?;
        let visits = cx.read(&self.settings.visits.read_only())?;
        if std::mem::replace(&mut self.visits, visits) != visits {
            self.forget();
            cx.request_layout();
        }
        let seen = Seen {
            revision: cx.read(&self.revision)?,
            spacing: cx.read(&self.settings.spacing.read_only())?,
            compact: cx.read(&self.settings.compact.read_only())?,
            hex: cx.read(&self.settings.hex.read_only())?,
            armed: armed.filter(|armed| clips.len() == 1 && clips.contains(armed)),
            pattern: cx.read(&self.pattern)?,
            draft: None,
        };
        let seen = Seen {
            draft: self.read_draft(cx, seen.revision)?,
            ..seen
        };
        let selection = cx.read(&self.inspector.selection.read_only())?;
        let position = cx.read_paint(&self.position)?;
        let follow = cx.read(&self.follow.read_only())?;
        if self.seen.as_ref() != Some(&seen) {
            let snapshot = self.owner.borrow().core.snapshot();
            let grid = snapshot.document().data().editor.row_grid;
            let spacing = (seen.spacing).unwrap_or(TickSpan::new(grid.ticks_per_row.as_u64()));
            let mut kept = true;
            let same = |old: &Seen| {
                (old.revision, old.spacing, &old.draft)
                    == (seen.revision, seen.spacing, &seen.draft)
            };
            if self.plan.is_none()
                || !self
                    .seen
                    .as_ref()
                    .is_some_and(|old| same(old) && old.compact == seen.compact)
            {
                if self.curves.drag.take().is_some() {
                    cx.cancel_input();
                }
                self.curves = Default::default();
                let before = self.plan.as_ref().map(|plan| self.slot(plan));
                let mut plan = Plan::of(&snapshot, spacing, seen.draft.as_deref());
                self.curve_error = None;
                if !seen.compact
                    && let Err(error) = plan.add_curves()
                {
                    plan.curves.clear();
                    self.curve_error = Some(Message::error(format!(
                        "Automation cannot be shown. {error}"
                    )));
                    cx.notifier().request();
                }
                self.meter = crate::app::arrangement::regular_meter(&snapshot);
                kept = self.keep(&plan, before.unwrap_or(0));
                if plan.slots.is_empty() {
                    self.release_keys();
                }
                self.plan = Some(plan);
            }
            let pattern = seen.pattern.filter(|pattern| {
                (self.seen.as_ref()).is_some_and(|old| old.pattern != Some(*pattern))
            });
            let moved = self
                .seen
                .as_ref()
                .is_some_and(|old| (old.spacing, old.compact) != (seen.spacing, seen.compact));
            self.seen = Some(seen);
            // A value that was typed for the old notes is not for the new ones.
            self.digits.clear();
            let note = self.focus.take();
            self.settle();
            self.follow_note(note);
            // What another panel has selected since then is taken over below instead.
            let ours = self.unsent || selection == self.selection();
            let before = (self.marked.clone(), self.several);
            self.remark(pattern);
            // A clip that was selected in the timeline stays selected with the same notes.
            if ours && (&self.marked, self.several) != (&before.0, before.1) {
                self.unsent = true;
                cx.notifier().request();
            }
            if moved || !kept {
                self.reveal();
            }
            cx.request_layout();
        }
        if !self.unsent && selection != self.selection() {
            let selected = selection.iter();
            self.marked = selected
                .flat_map(|(pattern, ids)| ids.iter().map(|id| (*pattern, *id)))
                .collect();
            self.foreign = true;
            self.several = false;
            self.origin = None;
            self.digits.clear();
            cx.request_layout();
        }
        let playing = (self.plan.as_ref()).and_then(|plan| Some(plan.row(position?)));
        let follow = follow && cx.motion() != pert_ui::MotionPreference::Reduced;
        let started = !std::mem::replace(&mut self.following, follow) && follow;
        if playing != self.playing || started {
            self.playing = playing;
            if let Some(row) =
                playing.filter(|_| follow && self.grab.is_none() && self.curves.drag.is_none())
            {
                self.first = row.saturating_sub(self.rows() / 2);
            }
        }
        Ok(())
    }

    fn measure(&self, _: &MeasureContext<'_>, space: Constraints) -> Result<Size, RuntimeError> {
        Ok(Size::new(space.width().unwrap_or(560.), GRID_HEIGHT)?)
    }

    fn arrange(&self, cx: &mut ArrangeContext<'_>, size: Size) -> Result<(), RuntimeError> {
        let metrics = ScrollbarMetrics::read(cx.measurement());
        self.size.set(Some((size, metrics)));
        Ok(())
    }

    fn focusable(&self) -> bool {
        true
    }

    fn input_reset(&mut self) {
        self.curves = Default::default();
        self.release_keys();
        self.digits.clear();
        if let Some((_, first)) = self.grab.take() {
            self.first = first;
        }
    }

    fn unmounted(&mut self) {
        self.input_reset();
    }

    fn cancel_input(&mut self, cx: &mut EventContext) {
        self.input_reset();
        cx.release_pointer();
        cx.invalidate(Invalidation::Paint);
    }

    fn focus_lost(&mut self, cx: &mut EventContext) -> Result<(), RuntimeError> {
        self.cancel_input(cx);
        Ok(())
    }

    fn deliver_notifications(&mut self, _: &mut EventContext) -> Result<(), RuntimeError> {
        if let Some(message) = self.curve_error.take() {
            self.message.set(message)?;
        }
        if self.unsent {
            self.publish()?;
        }
        let transform = &self.inspector.transform;
        if transform.draft.get()?.is_some()
            && self.seen.as_ref().is_none_or(|seen| seen.draft.is_none())
        {
            transform.cancel()?;
        }
        Ok(())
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
        if modifiers.alt || modifiers.primary() {
            return Ok(TextKeyOutcome::NotAnEditor);
        }
        match PlusMinus::read(input, transition, false) {
            PlusMinus::Step(code) => {
                let outcome = self.key(cx, KeyEvent { code, transition }, keyboard)?;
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

    fn tab_navigation(
        &mut self,
        cx: &mut EventContext,
        direction: pert_ui::FocusDirection,
        _: KeyTransition,
    ) -> Result<InputOutcome, RuntimeError> {
        self.tab(cx, direction)
    }

    fn keyboard_event(
        &mut self,
        cx: &mut EventContext,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<InputOutcome, RuntimeError> {
        self.key(cx, event, keyboard)
    }

    fn pointer_input(
        &mut self,
        cx: &mut EventContext,
        event: PointerEvent,
    ) -> Result<InputOutcome, RuntimeError> {
        self.pointer(cx, event)
    }

    fn inspect(&self) -> ComponentDetails {
        self.details()
    }

    fn paint(&self, p: &mut Painter) -> Result<(), DrawError> {
        self.paint_song(p)
    }
}
