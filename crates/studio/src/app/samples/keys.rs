//! The waveform and map follow the on-screen keyboard's patch.
use super::*;
use pert_ui::component::{KeyEvent, KeyTransition, KeyboardState};

impl Editor {
    pub(super) fn release_typing(&self) -> Result<(), RuntimeError> {
        self.typing.borrow_mut().finish(&self.playback)
    }

    pub(super) fn typing(
        &self,
        event: KeyEvent,
        keyboard: &KeyboardState,
    ) -> Result<bool, RuntimeError> {
        let Some(note) = crate::app::keyboard::pitch(event, keyboard, MidiNote::C4) else {
            return Ok(false);
        };
        let mut keys = self.typing.borrow_mut();
        match event.transition {
            KeyTransition::Pressed => keys.press(
                &self.playback,
                &self.instrument,
                &self.status,
                event.code,
                note,
                None,
            )?,
            KeyTransition::Released => {
                keys.release(&self.playback, event.code)?;
            }
            KeyTransition::Repeated | KeyTransition::UnmatchedRelease => {}
        }
        Ok(true)
    }
}
