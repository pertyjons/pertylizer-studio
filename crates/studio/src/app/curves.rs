//! Automation curves: how a parameter changes over the song.
//!
//! [`lane`] is the document's side of a curve, [`targets`] names what a lane can
//! change, [`shape`] follows the line between two points, [`editor`] draws and edits
//! it, and [`view`] puts the editor and its tools in a panel.
pub(super) mod bindings;
mod clipboard;
mod editor;
pub(super) use editor::{BEND_SPAN, Handle, SLIP};
mod lane;
mod motion;
pub(super) use motion::Motion;
mod notice;
mod picked;
mod rows;
mod shape;
mod targets;
mod view;
use super::{Session, SongOwner, objects::Browser, phrase::BAR};
use crate::components::status::Message;
use crate::{components::interval::FollowAnchor, document::Error};
pub(super) use clipboard::Copied;
use lane::{Knot, Lane, Owner, Target};
use pert_ui::prelude::*;
use perty_project::{
    authoring::{
        operations::{AtomicEdit, ProjectOperation as Op},
        revision::{ProjectRevision, ProjectSnapshot},
    },
    document::ProjectCandidate,
    identity::{AutomationLaneId, PatternId, PlacementId, TrackId},
    notes::TickSpan,
    timeline::Placement,
};
use picked::{Group, Picked, members};
pub(super) use rows::{Cell, CopiedRows, RowLane, Rows, rows};
use std::{cell::RefCell, rc::Rc};
pub(super) use view::{Host, KEY, window};

/// The least height of the curve, its ruler and the overview.
pub(super) const HEIGHT: f32 = crate::components::interval::HEADER + 72.;

/// What an editor has selected, before the document says whose lanes that means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Subject {
    Project,
    Arrangement {
        /// The track that was chosen by itself. It comes first while it exists.
        track: Option<TrackId>,
        placement: Option<PlacementId>,
    },
    Pattern(Option<PatternId>),
}

impl Subject {
    fn owner(self, data: &ProjectCandidate) -> Option<Owner> {
        let (track, placement) = match self {
            Self::Arrangement { track, placement } => (track, placement),
            Self::Project => return Some(Owner::Project),
            Self::Pattern(id) => return id.map(Owner::Pattern),
        };
        track
            .filter(|id| data.tracks.iter().any(|track| track.id() == *id))
            .or_else(|| {
                let placed = placement?;
                data.placements
                    .iter()
                    .find_map(|placement| match placement {
                        Placement::Pattern(p) if p.id == placed => Some(p.track),
                        _ => None,
                    })
            })
            .map(Owner::Track)
    }

    /// Why time cannot be shown. A pattern counts in quarters whatever the meter.
    fn unruled(self, snapshot: &ProjectSnapshot) -> Option<&'static str> {
        (matches!(self, Self::Arrangement { .. } | Self::Project)
            && !super::arrangement::regular_meter(snapshot))
        .then_some("Automation requires a constant 4/4 meter")
    }
}

/// How the editor divides time.
#[derive(Clone, Copy)]
pub(super) struct Sheet {
    /// The time in one column.
    unit: TickSpan,
    anchor: FollowAnchor,
    /// Where the curve starts, beside the scale. It matches the editor above.
    left: f32,
    /// The columns that fit before zooming.
    window: u32,
    /// Names a column in the ruler, by its number and width.
    label: fn(u32, f32) -> String,
}

pub(super) const SONG: Sheet = Sheet {
    anchor: FollowAnchor::Song,
    unit: BAR,
    left: super::arrangement::LEFT,
    window: 4,
    label: |column, _| format!("Bar {}", u64::from(column) + 1),
};
pub(super) const PATTERN: Sheet = Sheet {
    anchor: FollowAnchor::Pattern,
    unit: super::phrase::STEP,
    left: super::roll::LEFT,
    window: super::phrase::STEPS as u32,
    label: super::phrase::beat,
};

impl Sheet {
    fn column(self, at: TickSpan) -> f64 {
        at.as_u64() as f64 / self.unit.as_u64() as f64
    }

    fn ticks(self, column: f64) -> f64 {
        column * self.unit.as_u64() as f64
    }
}

/// What the tools and the curve share.
#[derive(Clone)]
struct Curves {
    song: SongOwner,
    revision: ReadSignal<ProjectRevision>,
    subject: ReadSignal<Subject>,
    project: Signal<bool>,
    /// The lane chosen last. Another owner shows its first lane instead.
    lane: Signal<Option<AutomationLaneId>>,
    picked: Signal<Picked>,
    snap: Signal<TickSpan>,
    /// The points copied last, in any of the panels.
    copied: Signal<Option<Copied>>,
    message: crate::console::EditorStatus,
    /// The curve on screen.
    editor: Rc<RefCell<Option<WidgetId>>>,
    /// The parameters offered last. The renderer looks through the whole song for them.
    offered: Rc<RefCell<Option<Offered>>>,
}

type Offered = (ProjectRevision, Owner, Rc<Vec<targets::Section>>);

/// The lanes of the selected track or pattern.
struct Shown {
    owner: Owner,
    lanes: Vec<Lane>,
    current: Option<usize>,
}

impl Shown {
    fn lane(&self) -> Option<&Lane> {
        self.lanes.get(self.current?)
    }
}

impl Curves {
    fn new(ui: &Runtime, session: &Session, host: Host, project: Signal<bool>) -> Self {
        let objects: &Browser = &session.nav.objects;
        Self {
            song: session.owner.clone(),
            revision: objects.revision(),
            subject: host.subject,
            project,
            lane: host.lane,
            picked: ui.signal(Picked::default()),
            snap: ui.signal(super::phrase::STEP),
            copied: session.copied_lane.clone(),
            message: host.message,
            editor: Rc::default(),
            offered: Rc::default(),
        }
    }

    fn snapshot(&self) -> ProjectSnapshot {
        self.song.borrow().core.snapshot()
    }

    /// Shows a lane that the user chose, and gives its curve the keyboard. A menu takes
    /// the keyboard back when it closes, so this waits until then.
    fn open(&self, cx: &EventContext, lane: Option<AutomationLaneId>) -> Result<(), RuntimeError> {
        self.lane.set(lane)?;
        let editor = self.editor.borrow().clone();
        cx.defer(move |ui| match editor {
            Some(editor) if ui.can_focus(&editor)? => ui.focus(&editor),
            _ => Ok(()),
        })?;
        Ok(())
    }

    fn sections(
        &self,
        snapshot: &ProjectSnapshot,
        owner: Owner,
    ) -> Result<Rc<Vec<targets::Section>>, Error> {
        if let Some((revision, from, sections)) = &*self.offered.borrow()
            && (*revision, *from) == (snapshot.revision(), owner)
        {
            return Ok(sections.clone());
        }
        let sections = Rc::new(targets::sections(snapshot, owner)?);
        *self.offered.borrow_mut() = Some((snapshot.revision(), owner, sections.clone()));
        Ok(sections)
    }

    fn shown(
        snapshot: &ProjectSnapshot,
        subject: Subject,
        chosen: Option<AutomationLaneId>,
    ) -> Option<Shown> {
        let data = snapshot.document().data();
        let owner = subject.owner(data)?;
        let lanes = owner.lanes(data)?;
        let current = lanes
            .iter()
            .position(|lane| Some(lane.id) == chosen)
            .or((!lanes.is_empty()).then_some(0));
        Some(Shown {
            owner,
            lanes,
            current,
        })
    }

    /// Applies one edit to the document that `revision` names, and reports a refusal.
    fn save(
        &self,
        revision: ProjectRevision,
        edit: impl FnOnce(&ProjectSnapshot) -> Result<Op, Error>,
    ) -> Result<bool, RuntimeError> {
        self.save_all(revision, |snapshot| Ok(vec![edit(snapshot)?]))
    }

    /// The same for several edits that are undone together.
    fn save_all(
        &self,
        revision: ProjectRevision,
        edit: impl FnOnce(&ProjectSnapshot) -> Result<Vec<Op>, Error>,
    ) -> Result<bool, RuntimeError> {
        let snapshot = self.snapshot();
        let result = if snapshot.revision() == revision {
            edit(&snapshot).and_then(|ops| {
                let mut song = self.song.borrow_mut();
                song.apply_all(AtomicEdit::new(ops))
            })
        } else {
            Err("Project changed. Try again".into())
        };
        let saved = result.is_ok();
        self.message.set(Message::outcome(result))?;
        Ok(saved)
    }
}
