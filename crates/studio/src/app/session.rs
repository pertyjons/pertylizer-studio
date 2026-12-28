//! State kept by one mounted document.
use super::*;

pub(super) type SongOwner = Rc<std::cell::RefCell<crate::song::Song>>;

/// Retained by the mounted document. Runtime commands only borrow the active session.
pub(super) struct Session {
    pub(super) samples: Rc<samples::Editor>,
    pub(super) pattern_tracker: Signal<bool>,
    /// The panels of Patterns, and the lane that its Automation panel shows.
    pub(super) pattern_panels: pert_ui::ToolWindowController,
    pub(super) pattern_lane: Signal<Option<perty_project::identity::AutomationLaneId>>,
    /// The automation points copied last.
    pub(super) copied_lane: Signal<Option<curves::Copied>>,
    pub(super) mixer: Rc<mixer::Mixer>,
    pub(super) audition: Rc<playback::Controller>,
    pub(super) recorder: Rc<record::Recorder>,
    pub(super) owner: SongOwner,
    pub(super) projection: Rc<canvas::Palette>,
    pub(super) instruments: context::Instruments,
    pub(super) nav: workspace::Navigation,
    pub(super) palette: pert_ui::CommandPaletteController,
}
