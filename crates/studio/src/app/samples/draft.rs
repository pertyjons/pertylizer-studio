//! Keep unapplied Inspector text through refreshes, including invalid input.
use super::*;

pub(super) struct Draft {
    zone: SampleZone,
    text: Vec<(Signal<String>, String)>,
    looping: Signal<bool>,
    initial: bool,
    stale: bool,
}

impl Draft {
    pub(super) fn new(
        zone: SampleZone,
        fields: impl IntoIterator<Item = Signal<String>>,
        looping: Signal<bool>,
    ) -> Result<Self, Error> {
        let mut text = Vec::new();
        for field in fields {
            let value = field.get()?;
            text.push((field, value));
        }
        Ok(Self {
            zone,
            text,
            initial: looping.get()?,
            looping,
            stale: false,
        })
    }

    fn dirty(&self) -> Result<bool, RuntimeError> {
        for (signal, initial) in &self.text {
            if signal.get()? != *initial {
                return Ok(true);
            }
        }
        Ok(self.looping.get()? != self.initial)
    }
}

impl Editor {
    pub(super) fn clear_removed_draft(&self) -> Result<(), Error> {
        if let Some(old) = self.draft.take()
            && old.dirty()?
        {
            self.status
                .set("Edited zone removed · discarded its unsaved fields".into())?;
        }
        Ok(())
    }

    pub(super) fn check_draft(&self) -> Result<(), Error> {
        if let Some(draft) = self.draft.borrow().as_ref()
            && draft.dirty()?
        {
            return Err("Apply or revert the zone before changing the selection".into());
        }
        Ok(())
    }

    pub(super) fn track_draft(&self, mut next: Draft) -> Result<(), Error> {
        let mut slot = self.draft.borrow_mut();
        if let Some(old) = slot.as_ref()
            && old.dirty()?
        {
            if old.zone.id() == next.zone.id() {
                for ((from, _), (to, _)) in old.text.iter().zip(&next.text) {
                    to.set(from.get()?)?;
                }
                next.looping.set(old.looping.get()?)?;
                next.stale = old.stale || old.zone != next.zone;
                if next.stale {
                    self.status
                        .set("Saved zone changed · revert before editing".into())?;
                }
            } else {
                self.status
                    .set("Edited zone removed · discarded its unsaved fields".into())?;
            }
        }
        *slot = Some(next);
        Ok(())
    }

    pub(super) fn ensure_current(&self, z: SampleZone) -> Result<(), Error> {
        if self
            .draft
            .borrow()
            .as_ref()
            .is_none_or(|d| d.zone != z || d.stale)
        {
            return Err("Saved zone changed · revert before editing".into());
        }
        Ok(())
    }
    pub(super) fn revert_draft(&self) -> Result<(), Error> {
        if let Some(draft) = self.draft.borrow_mut().as_mut() {
            for (field, initial) in &draft.text {
                field.set(initial.clone())?;
            }
            draft.looping.set(draft.initial)?;
            draft.stale = false;
        }
        self.status.set(crate::components::status::Message::info(
            "Zone fields restored",
        ))?;
        Ok(())
    }
}
