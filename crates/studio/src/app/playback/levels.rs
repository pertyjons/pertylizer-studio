//! Meter windows on their way to the screen.
use super::*;

/// Windows joined before a reading is on screen, about one second. A view that
/// stays hidden longer starts over and says so, rather than collect the song.
const JOINED: u8 = 20;

/// The latest readings, with what came before them that no view has shown.
#[derive(PartialEq)]
#[must_use]
pub(in crate::app) struct MeterWindow {
    levels: Arc<MixerLevels>,
    joined: u8,
    shown: Cell<bool>,
}

impl MeterWindow {
    /// Follows `previous`. Several reports can arrive between two frames, and
    /// only the last value of a signal is painted.
    pub(super) fn after(previous: Option<&Self>, levels: Arc<MixerLevels>) -> Self {
        let mut window = Self {
            levels,
            joined: 1,
            shown: Cell::new(false),
        };
        if let Some(unseen) = previous.filter(|p| !p.shown.get()) {
            if unseen.joined < JOINED {
                let mut joined = unseen.levels.as_ref().clone();
                joined.append(&window.levels);
                window.levels = Arc::new(joined);
                window.joined = unseen.joined + 1;
            } else {
                Arc::make_mut(&mut window.levels).mark_gap();
            }
        }
        window
    }

    /// What remains to be shown when a new plan replaces the measured one.
    pub(super) fn retired(&self) -> Option<Self> {
        if self.shown.get() {
            return None;
        }
        let mut levels = self.levels.as_ref().clone();
        levels.retire_sources();
        Some(Self {
            levels: Arc::new(levels),
            joined: self.joined,
            shown: Cell::new(false),
        })
    }

    /// The readings for a view that paints them now.
    pub(in crate::app) fn show(&self) -> &MixerLevels {
        self.shown.set(true);
        &self.levels
    }

    #[cfg(test)]
    pub(in crate::app) fn levels(&self) -> &MixerLevels {
        &self.levels
    }
}
