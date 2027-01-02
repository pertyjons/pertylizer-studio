//! The part of the song that playback goes around in, in a strip under the bar numbers.
mod gesture;
mod paint;
use super::*;
use pert_ui::{ContextMenuController, MenuItem};
use std::{cell::OnceCell, rc::Rc};

pub(super) use gesture::Drag;

/// The height of the strip, which begins at [`START`]. It is low to leave room for the tracks.
pub(super) const STRIP: f32 = 13.;
const START: f32 = crate::components::interval::HEADER;

/// The edit that goes around from `start` to `end`.
pub(super) fn around(start: SongTick, end: SongTick) -> Op {
    Op::SetLoop(Some(TransportLoop {
        start,
        end,
        enabled: true,
    }))
}

/// What the strip and its menu do with the loop.
#[derive(Clone)]
pub(super) struct Actions {
    pub marks: marks::Marks,
    /// Opens the menu, which lies around the timeline.
    pub opener: Rc<OnceCell<ContextMenuController>>,
}

impl Actions {
    fn switch(&self) -> Result<(), RuntimeError> {
        self.marks.apply(|snapshot| {
            let region = snapshot.document().data().transport.loop_region;
            Ok(Op::SetLoop(region.map(|region| TransportLoop {
                enabled: !region.enabled,
                ..region
            })))
        })?;
        Ok(())
    }

    pub fn menu(&self) -> Vec<MenuItem> {
        let (switched, gone) = (self.clone(), self.marks.clone());
        vec![
            MenuItem::new("switch-loop", "Turn on or off", move |_| switched.switch()),
            MenuItem::new("remove-loop", "Remove loop", move |_| {
                gone.apply(|_| Ok(Op::SetLoop(None))).map(|_| ())
            }),
        ]
    }
}
