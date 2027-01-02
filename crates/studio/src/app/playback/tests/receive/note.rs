//! Reports about a held key or a pattern loop.
use super::*;

fn key(latch: bool) -> Result<(ProjectSnapshot, Rig), Error> {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(
        &snapshot,
        Source::Key(instrument()?, MidiNote::A4, None),
        latch,
    )?;
    rig.play(&snapshot)?;
    Ok((snapshot, rig))
}

fn release(rig: &Rig) {
    rig.press.release.store(true, Ordering::Release);
}

#[test]
fn preparation_logs_each_warning_and_keeps_one_footer() -> TestResult {
    let (_, rig) = key(false)?;
    let warnings = vec!["Missing send".into(), "Lane 1 · no target".into()];
    rig.send(Event::Prepared(RATE, BTreeSet::new(), warnings))?;
    assert_eq!(
        rig.state().warning.get()?,
        "Missing send · Lane 1 · no target"
    );
    let entries = rig.console.entries()?;
    let warnings: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry.source == crate::console::Source::Audio
                && entry.level == crate::console::Level::Warning
        })
        .map(|entry| entry.message.as_str())
        .collect();
    assert_eq!(warnings, ["Lane 1 · no target", "Missing send"]);
    Ok(())
}

#[test]
fn a_held_key_shows_its_sound_until_release() -> TestResult {
    let (snapshot, rig) = key(false)?;
    let state = rig.state();
    let targets = BTreeSet::from([cutoff()?]);
    let rate = DeviceSampleRate::CD_QUALITY;
    rig.send(Event::Prepared(rate, targets.clone(), vec![]))?;
    assert_eq!(state.rate.get(), rate);
    let event = Event::Prepared(RATE, targets.clone(), vec!["Late".into()]);
    rig.send(event)?;
    assert_eq!(*state.available.borrow(), Some(targets));
    assert_eq!(state.warning.get()?, "Late");
    assert_eq!(state.status.get()?, "Before");
    rig.send(Event::Silent)?;
    assert_eq!(state.status.get()?, "No signal yet · A4 · Instrument 23");
    let voices = VoiceCount::measured(2);
    rig.send(Event::Rendering(voices, None))?;
    assert_eq!(
        state.status.get()?,
        "Rendering A4 · Instrument 23 · 2 voices · No audio output"
    );
    rig.send(Event::Rendering(voices, Some(RATE)))?;
    let rendering = "Rendering A4 · Instrument 23 · 2 voices · Audio · 48000 Hz";
    assert_eq!(state.status.get()?, rendering);
    // Arrangement and loop reports do not concern a key.
    rig.send(Event::ArrangementWarning(
        snapshot.revision(),
        "Other".into(),
    ))?;
    rig.send(Event::ArrangementPrepared(RATE, BTreeSet::new(), vec![]))?;
    rig.send(Event::Bar(snapshot.revision(), vec!["Bar".into()]))?;
    assert_eq!(state.warning.get()?, "Late");
    release(&rig);
    rig.send(Event::Silent)?;
    rig.send(Event::Rendering(voices, None))?;
    assert_eq!(state.status.get()?, rendering);
    assert!(!state.settled.get());
    rig.send(Event::Released(false))?;
    assert!(state.settled.get());
    assert_eq!(
        state.status.get()?,
        "Released A4 · No signal before release"
    );
    rig.send(Event::Released(true))?;
    let released = "Released A4 · Instrument 23 · No audio output";
    assert_eq!(state.status.get()?, released);
    assert!(!rig.ended()?);
    // The end keeps the text and cancels an edit nothing will confirm.
    let waiting = rig.publish(Phase::Preview, 700.)?.id;
    state.waiting.set(Some((waiting, Phase::Preview)));
    rig.send(Event::Finished)?;
    assert!(rig.ended()?);
    assert_eq!(state.status.get()?, released);
    assert_eq!(state.live.get()?, "Preview cancelled");
    Ok(())
}

#[test]
fn a_long_tail_is_cut_with_a_message() -> TestResult {
    let (_, rig) = key(false)?;
    release(&rig);
    rig.send(Event::TailLimit)?;
    assert!(rig.ended()?);
    assert_eq!(
        rig.state().status.get()?,
        "Released A4 · Preview tail stopped after 30 seconds"
    );
    Ok(())
}

#[test]
fn a_failure_disarms_hold_only_while_the_key_is_latched() -> TestResult {
    for (latch, released, hold) in [
        (true, false, false),
        (true, true, true),
        (false, false, true),
    ] {
        let (_, rig) = key(latch)?;
        let state = rig.state();
        if released {
            release(&rig);
        }
        state.hold.set(true)?;
        let waiting = rig.publish(Phase::Preview, 700.)?.id;
        state.waiting.set(Some((waiting, Phase::Preview)));
        rig.send(Event::Failed("no route".into()))?;
        assert!(rig.ended()?);
        assert_eq!(state.hold.get()?, hold);
        // The failure explains itself, without a cancelled preview.
        assert_eq!(state.waiting.get(), None);
        assert_eq!(state.live.get()?, "");
        assert_eq!(
            state.status.get()?,
            "Cannot preview A4 · Instrument 23 · no route"
        );
    }
    Ok(())
}

#[test]
fn a_loop_reports_the_bar_that_plays_the_latest_notes() -> TestResult {
    let mut song = crate::app::arrangement::lab()?;
    let before = song.core.snapshot();
    let data = before.document().data();
    let (instrument, pattern) = (data.instruments[0].id, data.patterns[0].id);
    let bar = crate::app::phrase::Bar::read(&before, pattern)?;
    let latest = rename(&mut song)?.revision();
    let sequence = sequence::Sequence::new(bar, latest, None, Default::default());
    let source = Source::Pattern(instrument, MidiNote::A4, sequence);
    let rig = Rig::new(&before, source, false)?;
    let state = rig.state();
    state.live.set("Updating".into())?;
    // An older bar shows its warning and never clears one.
    rig.send(Event::Bar(before.revision(), vec!["Late note".into()]))?;
    assert_eq!(state.warning.get()?, "Late note");
    rig.send(Event::Bar(before.revision(), vec![]))?;
    assert_eq!(state.warning.get()?, "Late note");
    assert_eq!(state.live.get()?, "Updating");
    rig.send(Event::Bar(latest, vec!["Loud note".into()]))?;
    assert_eq!(state.warning.get()?, "Loud note");
    rig.send(Event::Bar(latest, vec![]))?;
    assert_eq!(state.warning.get()?, "");
    let ordinal = latest.ordinal().as_u64();
    let id = pattern.as_u64();
    assert_eq!(
        state.live.get()?,
        format!("Loop · Pattern {id} · revision {ordinal}")
    );
    // A refused bar keeps the earlier notes, unless a newer one is on its way.
    rig.send(Event::BarRefused(
        before.revision(),
        vec!["Old".into()],
        vec![],
    ))?;
    assert_eq!(state.warning.get()?, "");
    let lost = || vec!["Lost".to_owned()];
    rig.send(Event::BarRefused(
        before.revision(),
        vec!["Old".into()],
        lost(),
    ))?;
    assert_eq!(state.warning.get()?, "Lost");
    rig.send(Event::BarRefused(latest, vec!["Too high".into()], lost()))?;
    assert_eq!(state.warning.get()?, "Too high");
    assert!(state.live.get()?.contains("before the last change"));
    use perty_project::notes::{ClipTick, TickSpan};
    let mut heard = sequence::Heard {
        key: MidiNote::A4,
        velocity: perty_project::notes::NoteVelocity::new(perty_project::sampling::UnitValue::MAX),
        pass: perty_render::owned_patch::jobs::LoopPassIndex::new(2),
        start: ClipTick::new(1005),
        held: None,
    };
    rig.send(Event::Heard(heard))?;
    assert_eq!(state.heard.get()?, "Played A4 at 1.2.045 · pass 3");
    heard.held = Some(TickSpan::new(230));
    rig.send(Event::Heard(heard))?;
    assert_eq!(
        state.heard.get()?,
        "Played A4 at 1.2.045 · pass 3 · 230 ticks"
    );
    // The release adds nothing to the history.
    let recent = state.recent.get()?;
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].place, Some((heard.pass, heard.start)));
    let length = TickSpan::new(3840);
    let parts = state.take.get()?.parts(pattern, length, None);
    let shown: Vec<_> = parts
        .iter()
        .map(|p| (p.tone.start, p.tone.length))
        .collect();
    assert_eq!(shown, [(heard.start, TickSpan::new(230))]);
    rig.controller.stop()?;
    assert_eq!(state.take.get()?, Take::default());
    Ok(())
}

#[test]
fn the_looping_instrument_can_be_played_along_with() -> TestResult {
    let song = crate::app::arrangement::lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let (instrument, pattern) = (data.instruments[0].id, data.patterns[0].id);
    let bar = crate::app::phrase::Bar::read(&snapshot, pattern)?;
    let sequence = sequence::Sequence::new(bar, snapshot.revision(), None, Default::default());
    let rig = Rig::new(
        &snapshot,
        Source::Pattern(instrument, MidiNote::A4, sequence),
        false,
    )?;
    let other = InstrumentId::try_from(9999)?;
    assert!(!rig.controller.press(other, MidiNote::C4)?);
    assert!(
        rig.state()
            .status
            .get()?
            .starts_with("Stop the current loop")
    );
    // Ending the gesture in either way leaves the loop playing.
    for cancel in [false, true] {
        assert!(rig.controller.press(instrument, MidiNote::C4)?);
        assert_eq!(rig.controller.held(), Some((instrument, MidiNote::C4)));
        if cancel {
            rig.controller.cancel_keyboard();
        } else {
            rig.controller.pointer_up()?;
        }
        assert_eq!(rig.controller.held(), None);
        assert!(rig.controller.looping());
    }
    Ok(())
}

#[test]
fn only_the_rejected_key_can_clear_its_physical_hold() -> TestResult {
    let (_, old) = key(false)?;
    let stale = old.controller.key_owner().ok_or("missing first owner")?;
    let (_, rig) = key(false)?;
    let owner = rig.controller.key_owner().ok_or("missing current owner")?;
    rig.state().physical.set(rig.press.source.patch());
    rig.send(Event::Failed("Invalid patch".into()))?;
    assert!(!stale.active(&rig.controller));
    assert!(owner.active(&rig.controller));
    rig.controller.join(MidiNote::C4)?;
    assert!(rig.controller.recent().get()?.is_empty());
    rig.controller.pointer_up()?;
    assert!(!owner.active(&rig.controller));
    Ok(())
}
