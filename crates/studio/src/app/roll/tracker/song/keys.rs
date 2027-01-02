//! Keys that play and write notes. They write only inside the selected clip.
use super::*;
use crate::components::status::Message;
use std::rc::Rc;

const OUTSIDE: &str = "Keys only sound here. They write notes in the one selected clip";

/// Where a chord is written. It is held from the first key to the last release.
struct Target {
    placement: PlacementId,
    pattern: PatternId,
    revision: ProjectRevision,
    start: ClipTick,
    voice: usize,
}

pub(super) struct Held {
    tones: Vec<Tone>,
    target: Option<Target>,
    token: Rc<()>,
}

impl Held {
    pub fn pitches(&self) -> impl Iterator<Item = MidiNote> + '_ {
        self.tones.iter().map(|tone| tone.pitch)
    }
}

impl SongTracker {
    /// Whether this is the one clip that the timeline has selected.
    pub(super) fn is_armed(&self, clip: PlacementId) -> Result<bool, RuntimeError> {
        let clips = self.inspector.clips.get()?;
        Ok(self.armed.get()? == Some(clip) && clips.len() == 1 && clips.contains(&clip))
    }

    /// Where the cursor is in the pattern of the selected clip, or why nothing is written.
    fn target(&self, plan: &Plan) -> Result<Result<Target, &'static str>, RuntimeError> {
        // The clip that the row names, also where two clips meet inside it.
        let Some(clip) = self.clip(plan) else {
            return Ok(Err(OUTSIDE));
        };
        if !self.is_armed(clip.id)? {
            return Ok(Err(OUTSIDE));
        }
        let voice = match plan.slots.get(self.slot(plan)) {
            Some(Slot::Voice(_, voice)) => *voice,
            // The column with the clips is before the first voice.
            Some(Slot::Curve(..)) => return Ok(Err("Select a note column to enter notes")),
            Some(Slot::Clips(_)) | None => 0,
        };
        let target = clip.local(self.cursor).map(|start| Target {
            placement: clip.id,
            pattern: clip.pattern,
            revision: plan.snapshot.revision(),
            start,
            voice,
        });
        Ok(target.ok_or("The clip is not heard where this row starts. Choose shorter Rows"))
    }

    /// Plays a key, and writes the chord when the last one comes up.
    pub(super) fn chord(&mut self, pitch: MidiNote, event: KeyEvent) -> Result<(), RuntimeError> {
        let Some(plan) = &self.plan else {
            return Ok(());
        };
        match event.transition {
            KeyTransition::Repeated => return Ok(()),
            KeyTransition::Pressed => {
                let velocity = self.settings.velocity.get()?.0;
                if self.held.is_none() {
                    let record = self.settings.record.get()? && !self.audition.taking();
                    let target = record.then(|| self.target(plan)).transpose()?;
                    let target = match target {
                        Some(Err(reason)) => {
                            self.message.set(reason.into())?;
                            None
                        }
                        Some(Ok(target)) => Some(target),
                        None => None,
                    };
                    self.held = Some(Held {
                        tones: Vec::new(),
                        target,
                        token: self.audition.stop_token(),
                    });
                }
                if let Some(held) = &mut self.held
                    && !held.pitches().any(|p| p == pitch)
                {
                    let start = held.target.as_ref().map(|target| target.start);
                    held.tones.push(Tone {
                        pitch,
                        start: start.unwrap_or(ClipTick::new(0)),
                        length: self.settings.length.get()?,
                        velocity,
                    });
                }
                return self.keys.press(
                    &self.audition,
                    &self.instrument,
                    &self.message,
                    event.code,
                    pitch,
                    Some(velocity),
                );
            }
            KeyTransition::Released | KeyTransition::UnmatchedRelease => {}
        }
        if !self.keys.release(&self.audition, event.code)? {
            return Ok(());
        }
        let Some(held) = self.held.take() else {
            return Ok(());
        };
        let Some(target) = held.target else {
            return Ok(());
        };
        if !Rc::ptr_eq(&held.token, &self.audition.stop_token()) {
            return Ok(());
        }
        let result = self.write(&target, &held.tones);
        let refused = result.err().map(Message::error);
        match refused {
            Some(reason) => self.message.set(reason),
            // Says which clip was written in, and how many share its pattern.
            None => self.tell().and_then(|()| self.advance()),
        }
    }

    fn write(&self, target: &Target, tones: &[Tone]) -> Result<(), crate::document::Error> {
        let snapshot = self.owner.borrow().core.snapshot();
        if snapshot.revision() != target.revision || !self.is_armed(target.placement)? {
            return Err("Pattern changed during entry. Try again".into());
        }
        let mut bar = Bar::grid(&snapshot, target.pattern)?;
        bar.poly |= self.inspector.poly.get()?;
        let spacing = self
            .plan
            .as_ref()
            .map(|plan| plan.spacing)
            .ok_or("Pattern changed during entry. Try again")?;
        let ops = voices::entered(&bar, spacing, tones, target.voice)?;
        self.owner.borrow_mut().apply_all(AtomicEdit::new(ops))
    }

    /// Goes on by the step that is chosen, to the last row at most.
    fn advance(&mut self) -> Result<(), RuntimeError> {
        let step = self.settings.advance.get()?.as_u64();
        if let Some(plan) = &self.plan {
            let next = SongTick::new(self.cursor.as_u64().saturating_add(step));
            if plan.row(next) < plan.count() {
                self.cursor = next;
            }
        }
        self.origin = None;
        self.reveal();
        self.mark();
        self.publish()
    }

    /// Lets go of keys that are held, without writing them.
    pub(super) fn release_keys(&mut self) {
        if self.held.take().is_some() {
            self.audition.release_monitor();
        }
        self.keys.cancel(&self.audition);
    }
}
