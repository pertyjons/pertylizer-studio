//! Typed edits of the notes of one pattern.
use super::*;
use crate::app::roll::tracker::entry::{Command, Targets};
use crate::components::status::Message;
use perty_project::notes::Note;

impl Entry for Roll {
    fn digits(&mut self) -> &mut String {
        &mut self.tracker.digits
    }
    fn chosen(&mut self) -> &mut Option<Code> {
        &mut self.tracker.chosen
    }
    fn settings(&self) -> &Settings {
        &self.options.tracker
    }
    fn field(&self) -> usize {
        self.tracker.field
    }
    fn hex(&self) -> bool {
        self.tracker.hex
    }
    fn spacing(&self) -> TickSpan {
        self.tracker.spacing
    }
    fn snap(&self) -> Result<TickSpan, RuntimeError> {
        Ok(self.snap)
    }
    fn codes(&self) -> Vec<Code> {
        let (Ok(bar), Some(id)) = (&self.bar, self.tracker.current()) else {
            return Vec::new();
        };
        bar.note(id).map(Code::of).unwrap_or_default()
    }
    fn any(&self) -> bool {
        !self.edited().is_empty()
    }
    fn all_have(&self, code: Code) -> bool {
        let has =
            |id| (self.bar.as_ref()).is_ok_and(|bar| bar.note(id).is_ok_and(|note| code.on(note)));
        self.edited().into_iter().all(has)
    }
    fn message(&self) -> &crate::console::EditorStatus {
        &self.message
    }
    fn stop_following(&self) -> Result<(), RuntimeError> {
        self.options.follow.set(false)
    }
    fn write_values(
        &self,
        value: &dyn Fn(&Note) -> Result<NoteValue, crate::document::Error>,
    ) -> Result<(), RuntimeError> {
        let ids = self.edited();
        match &self.bar {
            Ok(bar) if !ids.is_empty() => self.write(properties::changes_by(
                &bar.source,
                bar.id,
                &ids,
                value,
                bar.poly,
                Some(self.tracker.spacing),
            )),
            _ => Ok(()),
        }
    }
    fn write_offset(&self, offset: TickSpan) -> Result<(), RuntimeError> {
        self.write_values(&|note| {
            let row = anchor(note.start, self.tracker.spacing).as_u64();
            Ok(NoteValue::Start(ClipTick::new(row + offset.as_u64())))
        })
    }
    fn write_command(&self, command: Command) -> Result<(), RuntimeError> {
        let Ok(bar) = &self.bar else {
            return Ok(());
        };
        let targets = Targets::from([(bar.id, self.edited())]);
        self.write(command.ops(&bar.source, &targets))
    }
}

impl Roll {
    pub(super) fn write(
        &self,
        ops: Result<Vec<Op>, crate::document::Error>,
    ) -> Result<(), RuntimeError> {
        match ops {
            Ok(ops) => self.batch(ops),
            Err(error) => self.message.set(Message::error(error)),
        }
    }
}
