//! Undo, redo and the retained history budget.
use super::*;

pub(super) fn reclaim(core: &Document, target: HistoryByteCount) -> Result<(), Error> {
    let mut files = core.workspace.files.borrow_mut();
    loop {
        let app = files.application(&core.id)?;
        let applied = app.history_position().get();
        if applied <= 1
            || (applied <= RETAINED_HISTORY
                && app
                    .retained_history_bytes()
                    .ok_or("Unknown history storage charge")?
                    .as_u64()
                    <= target.as_u64())
        {
            break;
        }
        let _report = files.trim_history(&core.id, HistoryUnitCount::new(1))?;
    }
    Ok(())
}

impl Document {
    pub fn history_position(&self) -> Result<HistoryPosition, Error> {
        Ok(self
            .workspace
            .files
            .borrow()
            .application(&self.id)?
            .history_position())
    }

    pub fn next_redo(&self) -> Result<Option<OperationId>, Error> {
        let files = self.workspace.files.borrow();
        let app = files.application(&self.id)?;
        Ok(app
            .history()
            .get(app.history_position().get())
            .map(|change| change.operation()))
    }

    #[cfg(test)]
    pub fn history_len(&self) -> Result<usize, Error> {
        Ok(self
            .workspace
            .files
            .borrow()
            .application(&self.id)?
            .history()
            .len())
    }

    pub fn change_history(
        &mut self,
        expected: ExpectedRevision,
        direction: HistoryDirection,
    ) -> Result<(), Error> {
        let result = self
            .workspace
            .files
            .borrow_mut()
            .change_history(&self.id, expected, direction)?;
        self.update(result)
    }
}
