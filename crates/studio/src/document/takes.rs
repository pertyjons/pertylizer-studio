//! A recorded take is only in memory, so closing must not lose it unasked.
use super::*;

/// Held by whoever keeps a take. The document cannot close until it is dropped.
#[must_use]
pub(crate) struct OpenTake(Rc<std::cell::Cell<bool>>);

impl Drop for OpenTake {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl Document {
    pub fn open_take(&self) -> Result<OpenTake, Error> {
        if self.workspace.open_take.replace(true) {
            return Err("Apply or discard the recorded take first".into());
        }
        Ok(OpenTake(self.workspace.open_take.clone()))
    }

    pub(super) fn check_take(&self) -> Result<(), Error> {
        self.workspace.check_take()
    }
}

impl Workspace {
    pub(super) fn check_take(&self) -> Result<(), Error> {
        if self.open_take.get() {
            return Err("Apply or discard the recorded take first".into());
        }
        Ok(())
    }
}
