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
    /// The tempo that the song starts with, in beats per minute.
    pub(super) tempo: Signal<f64>,
    /// The bars of the song.
    pub(super) bars: Signal<perty_project::transport::SongBars>,
    pub(super) recorder: Rc<record::Recorder>,
    pub(super) owner: SongOwner,
    pub(super) projection: Rc<canvas::Palette>,
    pub(super) instruments: context::Instruments,
    pub(super) nav: workspace::Navigation,
    pub(super) opener: files::Opener,
    pub(super) palette: pert_ui::CommandPaletteController,
}

impl Session {
    /// What a click in an instrument list does. A pin keeps what the keys play.
    pub(super) fn choose_instrument(
        &self,
    ) -> impl Fn(perty_project::identity::InstrumentId) -> Result<(), RuntimeError> + Clone + 'static
    {
        let (palette, playing, status) = (
            self.projection.clone(),
            self.instruments.target(),
            self.nav.status.clone(),
        );
        move |id| {
            palette.choose_instrument(id)?;
            status.set(if playing.get()? == Some(id) {
                crate::components::status::Message::default()
            } else {
                "Another instrument is pinned. Unpin to play the selected one".into()
            })
        }
    }
}
