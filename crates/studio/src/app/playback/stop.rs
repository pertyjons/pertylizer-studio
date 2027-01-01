//! Release, hold and cancellation.
use super::*;

impl Controller {
    pub(in crate::app) fn pointer_up(&self) -> Result<(), RuntimeError> {
        if self.end_play_along() {
            return Ok(());
        }
        self.state.physical.set(None);
        if !self
            .state
            .current
            .borrow()
            .as_ref()
            .is_some_and(|p| p.latch)
        {
            self.release()?;
        }
        Ok(())
    }

    pub(in crate::app) fn hold_changed(&self, on: bool) -> Result<(), RuntimeError> {
        self.state.finish_cancel(true)?;
        if !on
            && self
                .state
                .current
                .borrow()
                .as_ref()
                .is_some_and(|p| p.latch)
        {
            self.release()?;
        }
        Ok(())
    }

    pub(super) fn release(&self) -> Result<(), RuntimeError> {
        if let Some(press) = self.state.current.borrow().as_ref()
            && let Source::Key(instrument, note, _) = press.source
            && !press.release.swap(true, Ordering::AcqRel)
        {
            self.state.physical.set(None);
            self.state.status.set(format!(
                "Releasing {} · Instrument {}",
                super::super::keyboard::note_name(note),
                instrument.as_u64()
            ))?;
        }
        Ok(())
    }

    /// Releases the key that is held over a loop. The loop plays on.
    fn end_play_along(&self) -> bool {
        if !self.looping() {
            return false;
        }
        let Some((_, note)) = self.state.physical.take() else {
            return false;
        };
        self.monitor(note, None);
        true
    }

    pub(in crate::app) fn cancel_keyboard(&self) {
        if self.end_play_along() {
            return;
        }
        if !self.playing_arrangement() {
            self.cancel_input();
        }
    }

    pub(in crate::app) fn cancel_input(&self) {
        self.cancel_with_reason("Preview stopped".into());
    }

    pub(super) fn cancel_with_reason(&self, message: String) {
        if let Some(press) = self.invalidate() {
            self.state.cancelled.replace(Some((press, message)));
            self.wake_ui();
        }
    }

    pub(in crate::app) fn stop(&self) -> Result<(), RuntimeError> {
        self.stop_token.replace(Rc::new(()));
        self.output_changed()?;
        self.state.hold.set(false)
    }

    // Safe even in phases where the runtime forbids signal writes.
    pub(super) fn invalidate(&self) -> Option<Arc<Press>> {
        self.state.physical.set(None);
        let press = self.state.current.take()?;
        press.stop.store(true, Ordering::Release);
        if let Source::Arrangement { updates, .. } = &press.source {
            updates.wake();
        }
        if let Some(output) = &press.output {
            output.cancel();
        }
        Some(press)
    }
}
