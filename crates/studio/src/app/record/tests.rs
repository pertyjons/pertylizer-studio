use super::*;
use crate::{document::app_error, song::Song};
use pert_ui::KeyCode;
use perty_core::midi::MidiNote;
use perty_project::{
    authoring::operations::{HistoryDirection, MusicalEdit, PatternTarget, ProjectOperation as Op},
    notes::NoteVelocity,
    sampling::UnitValue,
};
use std::time::{Duration, Instant};

type TestResult = Result<(), Box<dyn std::error::Error>>;

struct Lab {
    ui: Runtime,
    root: WidgetId,
    session: Rc<Session>,
    commands: commands::Commands,
}

impl Lab {
    /// A fast one-bar loop, so a pass takes one second. There is no audio device.
    fn new(notes: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let mut project = tracker_lab()
            .map_err(app_error)?
            .core
            .snapshot()
            .document()
            .candidate();
        project.transport.default_tempo = 240.0.try_into()?;
        project.transport.tempo_changes.clear();
        if !notes {
            project.patterns[0].notes.clear();
            project.patterns[0].note_order.clear();
        }
        Self::of(Song::of(project).map_err(app_error)?)
    }
    fn of(song: Song) -> Result<Self, Box<dyn std::error::Error>> {
        let mut ui = crate::test_runtime();
        ui.set_viewport(Viewport::new(1600., 1000., 1.)?)?;
        let commands = commands::Commands::new(&mut ui)?;
        let root = mount_with_commands(
            &mut ui,
            Rc::new(RefCell::new(song)),
            None,
            None,
            "test".into(),
            commands.clone(),
            None,
        )?;
        let session = commands.session()?;
        session.nav.show(
            &mut ui,
            workspace::Editor::Preview(preview::Workspace::Patterns),
            workspace::Visit::Open,
        )?;
        Driver::new(&mut ui).settle()?;
        session.recorder.count_in.set(false)?;
        Ok(Self {
            ui,
            root,
            session,
            commands,
        })
    }
    fn click(&mut self, key: &str) -> TestResult {
        // Arrangement holds the same panel, so look for it in Patterns.
        let root = if key.starts_with("record-") {
            let panels = self.ui.find_descendant(&self.root, "patterns-panels")?;
            panels.ok_or("patterns")?
        } else {
            self.root.clone()
        };
        let found = self.ui.find_descendant(&root, key)?.ok_or(key.to_owned())?;
        Driver::new(&mut self.ui).click(&found)?;
        Driver::new(&mut self.ui).settle()?;
        Ok(())
    }
    fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) -> TestResult {
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            Driver::new(&mut self.ui).settle()?;
            if ready(self) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                let r = &self.session.recorder;
                return Err(format!("{what}: {:?} {}", r.phase.get()?, r.message.get()?).into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn live(&self) -> Option<Rc<playback::Live>> {
        self.session.audition.recording().get().ok().flatten()
    }
    fn phase(&self) -> Phase {
        self.session.recorder.phase.get().unwrap_or(Phase::Ready)
    }
    fn key(&self, key: u8, on: bool) -> TestResult {
        let velocity = on.then(|| NoteVelocity::new(UnitValue::MAX));
        self.session.audition.monitor(MidiNote::new(key)?, velocity);
        Ok(())
    }
    /// Plays one short note and waits until the take holds `count` notes.
    fn play(&mut self, key: u8, count: usize) -> TestResult {
        self.key(key, true)?;
        self.until("key down", |lab| {
            lab.live().is_some_and(|l| l.notes == count)
        })?;
        self.key(key, false)
    }
    fn record(&mut self) -> TestResult {
        self.click("record")?;
        self.until("recording", |lab| lab.live().is_some())
    }
    fn stop_recording(&mut self) -> TestResult {
        self.click("record")?;
        self.until("review", |lab| lab.phase() == Phase::Review)
    }
    fn notes(&self) -> usize {
        let snapshot = self.session.owner.borrow().core.snapshot();
        snapshot.document().data().patterns[0].notes.len()
    }
    fn outcome(&self) -> Result<String, RuntimeError> {
        self.session.recorder.outcome.get()
    }
    fn undo(&mut self) -> TestResult {
        let mut song = self.session.owner.borrow_mut();
        let revision = song.core.snapshot().revision();
        song.core
            .change_history(revision.expected(), HistoryDirection::Undo)
            .map_err(app_error)?;
        Ok(())
    }
    /// Lowers the first note, as an edit in another view would.
    fn edit(&mut self) -> TestResult {
        let mut song = self.session.owner.borrow_mut();
        let snapshot = song.core.snapshot();
        let pattern = snapshot.document().data().patterns[0].id;
        let bar = phrase::Bar::read(&snapshot, pattern)?;
        let (note, mut tone) = bar.notes[0];
        tone.pitch = MidiNote::new(tone.pitch.as_u8() - 1)?;
        let draft = bar.replacement(note, tone).map_err(app_error)?;
        song.apply(Op::Musical(MusicalEdit::ReplaceNote {
            pattern: PatternTarget::Existing(pattern),
            note,
            draft,
        }))
        .map_err(app_error)?;
        Ok(())
    }
}

#[test]
fn a_take_is_recorded_reviewed_and_applied_as_one_step() -> TestResult {
    let mut lab = Lab::new(true)?;
    let before = lab.notes();
    lab.record()?;
    lab.play(72, 1)?;
    // Another view shows the same take, and recording goes on.
    lab.session.pattern_tracker.set(true)?;
    lab.play(76, 2)?;
    lab.until("second pass", |lab| lab.live().is_some_and(|l| l.pass == 2))?;
    lab.play(79, 3)?;
    lab.stop_recording()?;
    assert!(lab.session.audition.looping(), "the loop plays on");
    assert_eq!(lab.notes(), before);
    assert_eq!(lab.outcome()?, "Adds 3 notes");
    // The choice of passes is not an edit.
    lab.click("record-pass-1")?;
    assert_eq!(lab.outcome()?, "Adds 1 note");
    lab.click("record-pass-2")?;
    assert_eq!(lab.outcome()?, "Choose at least one pass");
    lab.click("record-pass-1")?;
    lab.click("record-pass-2")?;
    lab.click("record-listen")?;
    lab.click("record-apply")?;
    assert_eq!(lab.phase(), Phase::Ready);
    assert_eq!(lab.notes(), before + 3);
    let revision = lab.session.owner.borrow().core.snapshot().revision();
    lab.until("the loop follows", |lab| {
        lab.session
            .audition
            .status()
            .get()
            .is_ok_and(|s| s.contains(&format!("revision {}", revision.ordinal().as_u64())))
    })?;
    lab.undo()?;
    assert_eq!(lab.notes(), before);
    Ok(())
}

#[test]
fn a_take_that_lost_keys_can_be_applied() -> TestResult {
    let mut lab = Lab::new(true)?;
    let before = lab.notes();
    lab.record()?;
    lab.play(72, 1)?;
    lab.play(76, 2)?;
    // More keys at once than the queue holds end the take.
    for _ in 0..=128 {
        lab.key(79, true)?;
    }
    lab.until("review", |lab| lab.phase() == Phase::Review)?;
    let message = lab.session.recorder.message.get()?;
    assert!(message.contains("Some keys were lost"), "{message}");
    lab.click("record-apply")?;
    assert_eq!(lab.phase(), Phase::Ready);
    assert!(lab.notes() >= before + 2);
    lab.undo()?;
    assert_eq!(lab.notes(), before);
    Ok(())
}

#[test]
fn a_take_survives_a_conflicting_edit() -> TestResult {
    let mut lab = Lab::new(true)?;
    lab.record()?;
    lab.play(72, 1)?;
    lab.edit()?;
    lab.play(74, 2)?;
    lab.stop_recording()?;
    let before = lab.notes();
    assert_eq!(
        lab.outcome()?,
        "Adds 2 notes · The project has changed since"
    );
    lab.click("record-apply")?;
    let message = lab.session.recorder.message.get()?;
    assert_eq!(lab.notes(), before + 2, "{message}");
    lab.undo()?;
    assert_eq!(lab.notes(), before);
    Ok(())
}

/// A key can be played before the worker has shown anything of the take.
#[test]
fn step_record_leaves_the_keys_of_a_take_alone_from_the_start() -> TestResult {
    let mut lab = Lab::new(false)?;
    lab.session.pattern_tracker.set(true)?;
    lab.until("tracker", |_| true)?;
    lab.click("note-editor-step-record")?;
    lab.click("note-editor")?;
    let before = lab.notes();
    Driver::new(&mut lab.ui).key(KeyCode::KeyZ)?;
    assert_eq!(lab.notes(), before + 1, "step record writes");
    lab.session.recorder.toggle()?;
    assert!(lab.live().is_none());
    Driver::new(&mut lab.ui).key(KeyCode::KeyX)?;
    assert_eq!(lab.notes(), before + 1, "a take was asked for");
    lab.until("recording", |lab| lab.live().is_some())?;
    let live = lab.live().ok_or("live")?;
    lab.click("record")?;
    lab.until("ended", |lab| lab.phase() != Phase::Recording)?;
    lab.session.audition.deliver((*live).clone())?;
    assert!(lab.live().is_none(), "the end can overtake what was shown");
    // The key came just before the take or in it.
    if lab.phase() == Phase::Review {
        lab.click("record-discard")?;
    }
    lab.click("note-editor")?;
    // The row has a note now, so the click lands on a value of it. Go back to its pitch.
    for _ in 0..2 {
        Driver::new(&mut lab.ui).key(KeyCode::ArrowLeft)?;
    }
    Driver::new(&mut lab.ui).key(KeyCode::KeyX)?;
    assert_eq!(lab.notes(), before + 2, "step record writes again");
    Ok(())
}

/// A Mod Grid keeps this pattern from looping on its own.
#[test]
fn recording_ends_when_the_loop_cannot_start() -> TestResult {
    let song = tracker_lab().map_err(app_error)?;
    let mut project = song.core.snapshot().document().candidate();
    for instrument in &mut project.instruments {
        instrument.patch.graph.edges.clear();
    }
    let mut lab = Lab::of(Song::of(project).map_err(app_error)?)?;
    let before = lab.notes();
    for _ in 0..2 {
        lab.click("record")?;
        lab.until("ready again", |lab| lab.phase() == Phase::Ready)?;
        assert!(!lab.session.recorder.lit.get()?);
        assert_eq!(
            lab.session.recorder.message.get()?,
            "Playback failed before recording began"
        );
    }
    assert_eq!(lab.notes(), before);
    Ok(())
}

#[test]
fn stopping_keeps_the_take_and_protects_the_document() -> TestResult {
    // An empty pattern can be recorded in, and Panic is as safe as Stop.
    for stop in ["stop", "audition-panic"] {
        let mut lab = Lab::new(false)?;
        lab.record()?;
        lab.key(72, true)?;
        lab.until("key", |lab| lab.live().is_some_and(|l| l.notes == 1))?;
        lab.click(stop)?;
        lab.until("review", |lab| lab.phase() == Phase::Review)?;
        assert!(!lab.session.audition.looping());
        assert_eq!(lab.outcome()?, "Adds 1 note");
        let can_quit = |lab: &Lab| lab.session.owner.borrow().core.workspace.can_quit();
        assert!(lab.session.owner.borrow().core.close_intent().is_err());
        assert!(!can_quit(&lab).map_err(app_error)?);
        // A second recording must not replace the take.
        lab.click("record")?;
        assert_eq!(lab.phase(), Phase::Review);
        assert!(!lab.session.recorder.lit.get()?);
        lab.click("record-discard")?;
        assert_eq!((lab.phase(), lab.notes()), (Phase::Ready, 0));
        assert!(lab.session.owner.borrow().core.close_intent().is_ok());
        assert!(can_quit(&lab).map_err(app_error)?);
        // Without notes there is nothing to decide about.
        lab.record()?;
        lab.click("record")?;
        lab.until("ready", |lab| lab.phase() == Phase::Ready)?;
        assert_eq!(lab.session.recorder.message.get()?, "No keys were recorded");
        drop(lab.commands);
    }
    Ok(())
}

#[test]
fn a_held_note_needs_its_first_pass_and_an_explicit_trim() -> TestResult {
    let mut lab = Lab::new(true)?;
    lab.session.recorder.replace.set(true)?;
    lab.session.recorder.snap.set(Some(phrase::STEP))?;
    let before = lab.notes();
    lab.record()?;
    lab.key(72, true)?;
    lab.until("second pass", |lab| lab.live().is_some_and(|l| l.pass == 2))?;
    lab.key(72, false)?;
    lab.play(76, 2)?;
    lab.stop_recording()?;
    // Replace starts with the latest pass, which begins inside the held note.
    assert_eq!(
        lab.outcome()?,
        "A note began in the pass before. Choose that pass too"
    );
    assert!(!lab.session.recorder.applicable.get()?);
    lab.click("record-pass-1")?;
    assert!(
        lab.outcome()?
            .starts_with(&format!("Adds 2 notes · Removes {before}"))
    );
    lab.click("record-pass-2")?;
    assert!(lab.outcome()?.contains("or trim the note"));
    lab.click("record-trim")?;
    assert!(lab.outcome()?.contains("Trims 1"));
    lab.click("record-apply")?;
    assert_eq!(lab.notes(), 1);
    let snapshot = lab.session.owner.borrow().core.snapshot();
    let start = snapshot.document().data().patterns[0].notes[0].start;
    assert!(start.as_u64().is_multiple_of(phrase::STEP.as_u64()));
    lab.undo()?;
    assert_eq!(lab.notes(), before);
    Ok(())
}
