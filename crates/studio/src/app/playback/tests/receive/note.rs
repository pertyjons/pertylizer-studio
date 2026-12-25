//! Reports about a held key or a pattern loop.
use super::*;

fn key(latch: bool) -> Result<(ProjectSnapshot, Rig), Error> {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(&snapshot, Source::Key(instrument()?, MidiNote::A4), latch)?;
    rig.play(&snapshot)?;
    Ok((snapshot, rig))
}

fn release(rig: &Rig) {
    rig.press.release.store(true, Ordering::Release);
}

#[test]
fn a_held_key_shows_its_sound_until_release() -> TestResult {
    let (snapshot, rig) = key(false)?;
    let state = rig.state();
    let targets = BTreeSet::from([cutoff()?]);
    let rate = DeviceSampleRate::CD_QUALITY;
    rig.send(Event::Prepared(rate, targets.clone(), None))?;
    assert_eq!(state.rate.get(), rate);
    let event = Event::Prepared(RATE, targets.clone(), Some("Late".into()));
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
    rig.send(Event::ArrangementWarning("Other".into()))?;
    rig.send(Event::ArrangementPrepared(RATE, BTreeSet::new(), None))?;
    rig.send(Event::Bar(snapshot.revision(), Some("Bar".into())))?;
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
    assert_eq!(state.live.get()?, "Cutoff preview cancelled");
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
    let sequence = sequence::Sequence::new(bar, latest);
    let source = Source::Pattern(instrument, MidiNote::A4, sequence);
    let rig = Rig::new(&before, source, false)?;
    let state = rig.state();
    state.live.set("Updating".into())?;
    // An older bar shows its warning and never clears one.
    rig.send(Event::Bar(before.revision(), Some("Late note".into())))?;
    assert_eq!(state.warning.get()?, "Late note");
    rig.send(Event::Bar(before.revision(), None))?;
    assert_eq!(state.warning.get()?, "Late note");
    assert_eq!(state.live.get()?, "Updating");
    rig.send(Event::Bar(latest, Some("Loud note".into())))?;
    assert_eq!(state.warning.get()?, "Loud note");
    rig.send(Event::Bar(latest, None))?;
    assert_eq!(state.warning.get()?, "");
    let ordinal = latest.ordinal().as_u64();
    let id = pattern.as_u64();
    assert_eq!(
        state.live.get()?,
        format!("Loop · Pattern {id} · revision {ordinal}")
    );
    use perty_project::notes::{ClipTick, TickSpan};
    let mut heard = sequence::Heard {
        key: MidiNote::A4,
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
    Ok(())
}
