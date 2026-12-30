//! Records keys over a pattern loop, and applies the passes that are chosen.
//!
//! The document keeps the take and owns its commit. This holds what is chosen
//! in the panel, which both pattern editors share.
mod panel;
use super::*;
use crate::document::{Error, TakeCommit, recording_limits};
use perty_project::{
    authoring::{
        operations::NoteCommitMode,
        recording::{
            AttemptCapability, CaptureState, CarryOutPolicy, LoopCommitDraft, LoopCommitPreview,
            LoopNoteArmContext, LoopPassSelection, LoopSourceProgress, MappingEvidence,
            NoteDestination, OwnedLoopNoteProjection, RecordedPassCount, RecordedPassId,
            RecordingQuantization, ResultBinding, SourceInterval, preview_loop_commit,
        },
        revision::ProjectSnapshot,
    },
    automation::SongTick,
    identity::{InstrumentId, PatternId},
    notes::{ClipTick, TickSpan},
};
use perty_render::owned_patch::jobs::OverlayNote;
use phrase::Tone;
use playback::Part;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
};

/// Where recording stands. A finished take stays until it is applied or discarded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    Ready,
    Recording,
    Review,
}

/// One take in the document's care.
struct Take {
    arm: LoopNoteArmContext,
    attempt: AttemptCapability,
    /// The refused result, when an earlier attempt met a changed project.
    refused: Option<ResultBinding>,
    /// Empty while recording, and for a take that cannot be used.
    projection: Option<Rc<OwnedLoopNoteProjection>>,
}

/// A pass and the number of notes that start in it.
type PassRow = (RecordedPassId, usize);

pub(super) struct Recorder {
    owner: SongOwner,
    audition: Rc<playback::Controller>,
    pattern: ReadSignal<Option<PatternId>>,
    instrument: ReadSignal<Option<InstrumentId>>,
    take: RefCell<Option<Take>>,
    done: pert_ui::Mailbox<String>,
    replace: Signal<bool>,
    snap: Signal<Option<TickSpan>>,
    count_in: Signal<bool>,
    metronome: Signal<bool>,
    phase: Signal<Phase>,
    /// Lit in the transport while recording.
    lit: Signal<bool>,
    passes: Signal<Vec<PassRow>>,
    chosen: Signal<BTreeSet<RecordedPassId>>,
    trim: Signal<bool>,
    listen: Signal<bool>,
    /// What Apply would do, or why it cannot.
    outcome: Signal<String>,
    applicable: Signal<bool>,
    message: Signal<String>,
    panel: RefCell<Option<pert_ui::ToolWindowController>>,
    refreshing: Cell<bool>,
}

impl Recorder {
    pub(super) fn new(
        ui: &Runtime,
        owner: &SongOwner,
        audition: &Rc<playback::Controller>,
        pattern: ReadSignal<Option<PatternId>>,
        instrument: ReadSignal<Option<InstrumentId>>,
    ) -> Result<Rc<Self>, RuntimeError> {
        let slot: Rc<RefCell<std::rc::Weak<Self>>> = Rc::default();
        let receiver = slot.clone();
        // One take exists at a time, and it reports its end once.
        let done = ui.mailbox(pert_ui::Capacity::new(1)?, move |_, reason: String| {
            receiver
                .borrow()
                .upgrade()
                .map_or(Ok(()), |recorder| recorder.finished(&reason))
        })?;
        let recorder = Rc::new(Self {
            owner: owner.clone(),
            audition: audition.clone(),
            pattern,
            instrument,
            take: RefCell::default(),
            done,
            replace: ui.signal(false),
            snap: ui.signal(None),
            count_in: ui.signal(true),
            metronome: ui.signal(false),
            phase: ui.signal(Phase::Ready),
            lit: ui.signal(false),
            passes: ui.signal(Vec::new()),
            chosen: ui.signal(BTreeSet::new()),
            trim: ui.signal(false),
            listen: ui.signal(false),
            outcome: ui.signal(String::new()),
            applicable: ui.signal(false),
            message: ui.signal(String::new()),
            panel: RefCell::default(),
            refreshing: Cell::new(false),
        });
        slot.replace(Rc::downgrade(&recorder));
        Ok(recorder)
    }

    /// Starts recording, or ends it and leaves the loop playing.
    pub(super) fn toggle(&self) -> Result<(), RuntimeError> {
        match self.phase.get()? {
            Phase::Recording => self.audition.disarm(),
            Phase::Review => self
                .message
                .set("Apply or discard the take before recording again".into())?,
            Phase::Ready => {
                if let Err(error) = self.start() {
                    self.message.set(error.to_string())?;
                }
            }
        }
        if let Some(panel) = self.panel.borrow().as_ref() {
            let _changed = panel.expand("record-panel")?;
        }
        self.lit.set(self.phase.get()? == Phase::Recording)
    }

    fn start(&self) -> Result<(), Error> {
        let pattern = self.pattern.get()?.ok_or("Choose a pattern to record in")?;
        if self.audition.playing_arrangement() {
            return Err("Stop the arrangement before recording".into());
        }
        let playing = self.audition.looping_pattern();
        if playing.is_some_and(|id| id != pattern) {
            return Err("Another pattern is looping. Stop it first".into());
        }
        let base = self.owner.borrow().core.snapshot();
        let bar = phrase::Bar::recordable(&base, pattern)?;
        let arm = LoopNoteArmContext {
            pattern,
            source: SourceInterval::new(SongTick::new(0), SongTick::new(bar.length.as_u64()))?,
            base,
            destination: NoteDestination {
                origin: ClipTick::new(0),
                evidence: MappingEvidence::ExplicitPatternOrigin,
            },
            mode: if self.replace.get()? {
                NoteCommitMode::Replace
            } else {
                NoteCommitMode::Overdub
            },
            quantization: self
                .snap
                .get()?
                .map_or(RecordingQuantization::Off, RecordingQuantization::Grid),
            max_passes: RecordedPassCount::try_new(playback::PASSES)?,
        };
        if playing.is_none() {
            let instrument = self.instrument.get()?.ok_or("Choose an instrument first")?;
            if !self.audition.play_bar(instrument, bar)? {
                return Err("Could not start the loop. Check the preview status".into());
            }
        }
        let (source, handoff) = playback::handoff(self.done.sender());
        let attempt = self.owner.borrow().core.arm_take(arm.clone(), source)?;
        self.take.replace(Some(Take {
            arm,
            attempt,
            refused: None,
            projection: None,
        }));
        self.message.set(String::new())?;
        self.phase.set(Phase::Recording)?;
        self.audition.arm(playback::Arm {
            count_in: self.count_in.get()?,
            limits: recording_limits()?,
            handoff,
        })?;
        Ok(())
    }

    /// The worker has let go of the take, for whatever reason.
    fn finished(&self, reason: &str) -> Result<(), RuntimeError> {
        self.audition.recorded()?;
        self.message.set(reason.to_owned())?;
        if let Err(error) = self.review() {
            // An unusable take is kept until it is discarded, but it has no notes to show.
            self.passes.set(Vec::new())?;
            self.outcome.set(error.to_string())?;
            self.applicable.set(false)?;
            self.phase.set(Phase::Review)?;
        }
        self.lit.set(false)
    }

    fn review(&self) -> Result<(), Error> {
        let mut slot = self.take.borrow_mut();
        let take = slot.as_mut().ok_or("No take")?;
        let song = self.owner.borrow();
        let lost = match song.core.poll_take(&take.attempt)? {
            LoopSourceProgress::State(CaptureState::Complete) => false,
            LoopSourceProgress::State(CaptureState::Partial) => true,
            LoopSourceProgress::State(_) => {
                return Err("The recording did not end as it should. Discard the take".into());
            }
            LoopSourceProgress::Failed(problem) => {
                drop((song, slot));
                return self.nothing(problem);
            }
        };
        let projection = song.core.project_take(&take.attempt)?;
        let passes: Vec<PassRow> = projection
            .passes
            .iter()
            .map(|pass| {
                let starts = |s: &&_| -> bool {
                    let s: &perty_project::authoring::recording::ProjectedLoopSegment = s;
                    s.pass == *pass && s.attack
                };
                (*pass, projection.segments.iter().filter(starts).count())
            })
            .collect();
        let played: Vec<_> = passes.iter().filter(|(_, n)| *n > 0).map(|p| p.0).collect();
        let Some(&last) = played.last() else {
            drop((song, slot));
            return self.nothing("No keys were recorded");
        };
        // Overdubbed passes add up. A replacement is normally the latest attempt.
        let chosen = match take.arm.mode {
            NoteCommitMode::Overdub => played.into_iter().collect(),
            NoteCommitMode::Replace => BTreeSet::from([last]),
        };
        take.projection = Some(Rc::new(projection));
        drop((song, slot));
        self.passes.set(passes)?;
        self.chosen.set(chosen)?;
        self.phase.set(Phase::Review)?;
        if lost {
            self.message
                .set("Some keys were lost. The other notes can be applied".into())?;
        }
        self.refresh()?;
        Ok(())
    }

    /// Lets go of a take without notes, and says why there is none.
    fn nothing(&self, why: &str) -> Result<(), Error> {
        self.owner.borrow().core.discard_take()?;
        if self.message.get()?.is_empty() {
            self.message.set(why.to_owned())?;
        }
        Ok(self.clear()?)
    }

    fn clear(&self) -> Result<(), RuntimeError> {
        self.take.take();
        self.audition.layer(None)?;
        self.audition.kept().set(None)?;
        self.passes.set(Vec::new())?;
        self.chosen.set(BTreeSet::new())?;
        self.outcome.set(String::new())?;
        self.applicable.set(false)?;
        self.phase.set(Phase::Ready)
    }

    /// What the chosen passes would do to `base`.
    fn draft(&self, take: &Take, base: ProjectSnapshot) -> Result<LoopCommitDraft, Error> {
        let chosen = self.chosen.get()?.into_iter().collect::<Vec<_>>();
        if chosen.is_empty() {
            return Err("Choose at least one pass".into());
        }
        let carry_out = if self.trim.get()? {
            CarryOutPolicy::TrimToSelection
        } else {
            CarryOutPolicy::Refuse
        };
        let mut draft = take
            .arm
            .draft(LoopPassSelection::try_new(chosen)?, carry_out);
        // The first attempt must name the armed tempo. The outcome tells about a change.
        draft.acknowledge_original_tempo =
            base.document().data().transport != take.arm.base.document().data().transport;
        draft.base = base;
        Ok(draft)
    }

    fn choose(&self) -> Result<(), RuntimeError> {
        self.message.set(String::new())?;
        self.refresh()
    }

    /// Recomputes the preview after a choice.
    fn refresh(&self) -> Result<(), RuntimeError> {
        let base = self.owner.borrow().core.snapshot();
        self.follow(&base)
    }

    /// Recomputes the preview for a revision of the project. The document may be
    /// borrowed while it tells about a change, so the revision comes with the call.
    pub(super) fn follow(&self, base: &ProjectSnapshot) -> Result<(), RuntimeError> {
        // Applying changes the project, which asks for a preview in the middle of it.
        if self.refreshing.get() || self.phase.get()? != Phase::Review {
            return Ok(());
        }
        let slot = self.take.borrow();
        let Some(take) = slot.as_ref() else {
            return Ok(());
        };
        let Some(projection) = take.projection.clone() else {
            return Ok(());
        };
        let changed = base.revision() != take.arm.base.revision();
        let preview = self.draft(take, base.clone()).and_then(|draft| {
            Ok((
                preview_loop_commit(&draft, &projection, recording_limits()?)?,
                draft.acknowledge_original_tempo,
            ))
        });
        let chosen = self.chosen.get()?;
        let mut parts = playback::parts(&projection.segments, Some(0), |pass| {
            preview.is_err() || !chosen.contains(&pass)
        });
        let mut layer = None;
        match &preview {
            Ok((preview, tempo)) => {
                let mut text = describe(preview);
                if *tempo {
                    text.push_str(" · The tempo has changed since, and notes keep their beats");
                } else if changed {
                    text.push_str(" · The project has changed since");
                }
                parts.extend(preview.inserted_notes.iter().map(part));
                let listen = self.listen.get()? && preview.mode == NoteCommitMode::Overdub;
                let plain = phrase::Bar::recordable(base, take.arm.pattern).map(|_| ());
                if listen && let Err(reason) = plain {
                    text.push_str(&format!(" · Cannot be heard before Apply. {reason}"));
                }
                self.outcome.set(text)?;
                if listen && plain.is_ok() {
                    let notes = preview.inserted_notes.iter().map(|note| OverlayNote {
                        start: note.draft.start,
                        duration: note.draft.duration,
                        pitch: note.draft.pitch,
                        velocity: note.draft.velocity,
                    });
                    layer = Some((take.arm.pattern, notes.collect()));
                }
            }
            Err(error) => self.outcome.set(explain(&error.to_string()))?,
        }
        self.applicable.set(preview.is_ok())?;
        self.audition
            .kept()
            .set(Some(Rc::new((take.arm.pattern, parts))))?;
        self.audition.layer(layer)
    }

    fn apply(&self) -> Result<(), RuntimeError> {
        self.refreshing.set(true);
        let result = self.commit();
        self.refreshing.set(false);
        match result {
            Ok(message) => {
                self.clear()?;
                self.message.set(message)
            }
            Err(error) => {
                self.refresh()?;
                self.message.set(format!("Not applied · {error}"))
            }
        }
    }

    fn commit(&self) -> Result<String, Error> {
        let mut slot = self.take.borrow_mut();
        let take = slot.as_mut().ok_or("No take")?;
        let pattern = take.arm.pattern;
        let base = self.owner.borrow().core.snapshot();
        let draft = self.draft(take, base)?;
        // The first attempt always names the armed revision. If the project has moved
        // on, its refusal is what allows an attempt on the revision that was previewed.
        if take.refused.is_none() && draft.base.revision() != take.arm.base.revision() {
            let first = self.draft(take, take.arm.base.clone())?;
            let attempt = take.attempt.clone();
            match self.owner.borrow_mut().core.commit_take(&attempt, first)? {
                TakeCommit::Refused(result) => take.refused = Some(result),
                TakeCommit::Applied { .. } => return Err("The project changed unexpectedly".into()),
            }
        }
        if let Some(refused) = &take.refused {
            let retry = self
                .owner
                .borrow()
                .core
                .retry_take(refused, draft.clone())?;
            take.attempt = retry;
            take.refused = None;
        }
        self.audition.settle_layer(pattern, true);
        let attempt = take.attempt.clone();
        let reply = self.owner.borrow_mut().core.commit_take(&attempt, draft);
        self.audition.settle_layer(pattern, false);
        match reply? {
            TakeCommit::Applied { warning } => Ok(warning.map_or_else(
                || "Applied. Undo removes the whole take".to_owned(),
                |warning| format!("Applied · {warning}"),
            )),
            TakeCommit::Refused(result) => {
                take.refused = Some(result);
                Err("the project refused the notes. The take is kept".into())
            }
        }
    }

    fn discard(&self) -> Result<(), RuntimeError> {
        let result = self.owner.borrow().core.discard_take();
        match result {
            Ok(()) => {
                self.clear()?;
                self.message.set("Take discarded".into())
            }
            Err(error) => self.message.set(format!("Not discarded · {error}")),
        }
    }
}

fn part(note: &perty_project::authoring::recording::PreviewLoopNote) -> Part {
    Part {
        tone: Tone {
            start: note.draft.start,
            length: note.draft.duration,
            pitch: note.draft.pitch,
            velocity: note.draft.velocity,
        },
        pass: perty_render::owned_patch::jobs::LoopPassIndex::new(
            note.start_pass.as_u64().saturating_sub(1),
        ),
        latest: true,
        held: false,
        continued: false,
        recorded: true,
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn describe(preview: &LoopCommitPreview) -> String {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut text = format!(
        "Adds {}",
        count(preview.inserted_notes.len(), "note", "notes")
    );
    if preview.mode == NoteCommitMode::Replace {
        text.push_str(&format!(" · Removes {}", preview.replaced_notes.len()));
    }
    if !preview.carry_out_trims.is_empty() {
        text.push_str(&format!(" · Trims {}", preview.carry_out_trims.len()));
    }
    let over = preview.inserted_notes.iter().filter(|n| n.overhangs_window);
    let over = over.count();
    if over > 0 {
        text.push_str(&format!(" · {over} past the end of the pattern"));
    }
    text
}

/// Says in the panel's words why some passes cannot be used on their own.
fn explain(reason: &str) -> String {
    if reason.contains("carry-in") {
        "A note began in the pass before. Choose that pass too".into()
    } else if reason.contains("carries out") || reason.contains("carry-out") {
        "A note is held into the next pass. Choose that pass too, or trim the note".into()
    } else {
        reason.to_owned()
    }
}

#[cfg(test)]
mod tests;
