use pert_ui::prelude::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Workspace {
    Arrangement,
    Patterns,
    Mixer,
    Notes,
    Modulation,
    Samples,
    Analyze,
}

impl Workspace {
    pub(super) const ALL: [Self; 7] = [
        Self::Arrangement,
        Self::Patterns,
        Self::Mixer,
        Self::Notes,
        Self::Modulation,
        Self::Samples,
        Self::Analyze,
    ];
    /// The view that its objects are most closely connected to.
    pub(super) fn related(self) -> Self {
        match self {
            Self::Patterns => Self::Notes,
            Self::Mixer => Self::Modulation,
            Self::Modulation => Self::Mixer,
            _ => Self::Patterns,
        }
    }
    pub(super) fn destination(self) -> (&'static str, &'static str) {
        match self {
            Self::Arrangement => ("arrangement", "Arrangement"),
            Self::Patterns => ("piano-roll", "Patterns"),
            Self::Mixer => ("mixer", "Mixer"),
            Self::Notes => ("note-grid", "Note Grid"),
            Self::Modulation => ("mod-grid", "Mod Grid"),
            Self::Samples => ("samples", "Samples"),
            Self::Analyze => ("analyze", "Analyze"),
        }
    }

    pub(super) fn content(
        self,
        ui: &mut Runtime,
        session: &super::Session,
    ) -> Result<Element, RuntimeError> {
        match self {
            Self::Arrangement => super::arrangement::view(ui, session),
            Self::Patterns => super::roll::view(ui, session),
            Self::Mixer => super::mixer::view(ui, session),
            Self::Notes | Self::Modulation => session.nav.grids.view(ui, self),
            Self::Samples => session.samples.view(ui),
            Self::Analyze => session.audition.analyze.view(ui, session),
        }
    }
}
