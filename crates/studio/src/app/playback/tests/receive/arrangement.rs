//! Reports about the arrangement.
use super::*;

fn source(snapshot: &ProjectSnapshot) -> Source {
    Source::Arrangement {
        repeat: AtomicBool::new(false),
        seek: Default::default(),
        updates: Arc::new(ArrangementUpdates::new(snapshot.revision())),
    }
}

fn updates(rig: &Rig) -> Result<&ArrangementUpdates, Error> {
    match &rig.press.source {
        Source::Arrangement { updates, .. } => Ok(updates),
        _ => Err("arrangement".into()),
    }
}

/// The project waiting for the compiler, if any.
fn pushed(rig: &Rig) -> Result<Option<ProjectRevision>, Error> {
    let pending = updates(rig)?.pending.lock().map_err(|_| "poisoned")?;
    Ok(pending.as_ref().map(ProjectSnapshot::revision))
}

/// An arrangement of one bar.
fn arranged() -> Result<Song, Error> {
    use perty_project::authoring::operations::{ClipSource, PlaceClip, TrackTarget};
    let mut song = crate::app::arrangement::lab()?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    song.apply(ProjectOperation::PlaceClip(PlaceClip {
        source: ClipSource::Pattern {
            pattern: data.patterns[0].id,
            transpose: perty_core::Semitones::ZERO.try_into()?,
            gain: perty_core::Gain::UNITY.try_into()?,
        },
        track: TrackTarget::Existing(data.tracks[0].id()),
        start: SongTick::new(0),
        length_override: None,
        loop_mode: perty_project::timeline::LoopMode::Clip,
        node_bindings: Vec::new(),
    }))?;
    Ok(song)
}

#[test]
fn a_prepared_arrangement_shows_its_rate_and_warning() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    let state = rig.state();
    let targets = BTreeSet::from([cutoff()?]);
    let rate = DeviceSampleRate::CD_QUALITY;
    let event = Event::ArrangementPrepared(rate, targets.clone(), Some("Too loud".into()));
    rig.send(event)?;
    assert_eq!(
        state.status.get()?,
        "Playing arrangement · No audio output · 44100 Hz"
    );
    assert_eq!(state.warning.get()?, "Too loud");
    assert_eq!(state.rate.get(), rate);
    assert_eq!(*state.available.borrow(), Some(targets));
    rig.send(Event::ArrangementPrepared(rate, BTreeSet::new(), None))?;
    assert_eq!(state.warning.get()?, "");
    Ok(())
}

#[test]
fn an_installed_update_rebases_previews_and_rejections() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let _middle = write(&mut song, "/resonance", "0.4")?;
    let installed = write(&mut song, "/cutoff", "1300")?;
    let rig = Rig::new(&before, source(&before), false)?;
    let state = rig.state();
    *state.snapshot.borrow_mut() = installed.clone();
    updates(&rig)?.advance_synced_ordinal(installed.revision());
    let (kept, dropped, missing) = (field("/resonance")?, field("/drive")?, field("/none")?);
    for target in [cutoff()?, kept.clone(), dropped.clone(), missing.clone()] {
        rig.draft(target.clone(), 0.1)?;
        rig.reject(target)?;
    }
    let commit = rig.publish(Phase::Committed, 700.)?;
    let entry = (commit.id, before.clone());
    state.pending_committed.borrow_mut().push_back(entry);
    state.waiting.set(Some((commit.id, Phase::Committed)));
    // The device cannot play the new cutoff, so that preview has nothing to restore.
    state.rate.set(DeviceSampleRate::new(2_000)?);
    let targets = BTreeSet::from([cutoff()?, kept.clone(), missing.clone()]);
    let event = Event::ArrangementUpdated(installed.clone(), targets.clone(), Some("Loud".into()));
    rig.send(event)?;
    let drafts: Vec<_> = state
        .drafts
        .borrow()
        .iter()
        .map(|(target, draft)| (target.clone(), draft.restore_value.map(|v| v.as_f32())))
        .collect();
    assert_eq!(drafts, [(kept.clone(), Some(0.4))]);
    let rejected: BTreeSet<_> = state.rejected.borrow().keys().cloned().collect();
    assert_eq!(rejected, targets);
    let shown = state.rejection.get()?;
    assert!(
        shown.contains("resonance") && !shown.contains("drive"),
        "{shown}"
    );
    assert_eq!(rig.running(), Some(installed.revision()));
    assert!(state.pending_committed.borrow().is_empty());
    assert_eq!(state.waiting.get(), None);
    assert_eq!(*state.available.borrow(), Some(targets.clone()));
    assert_eq!(state.warning.get()?, "Loud");
    let ordinal = installed.revision().ordinal().as_u64();
    assert_eq!(state.arrangement_synced_ordinal.get(), ordinal);
    assert_eq!(
        state.live.get()?,
        format!("Arrangement · revision {ordinal}")
    );
    // At a rate that can play it, the cutoff restores to the installed value.
    state.rate.set(RATE);
    rig.draft(cutoff()?, 0.1)?;
    let preview = (rig.publish(Phase::Preview, 700.)?.id, Phase::Preview);
    state.waiting.set(Some(preview));
    rig.send(Event::ArrangementUpdated(installed, targets, None))?;
    let drafts = state.drafts.borrow();
    let restored = drafts.get(&cutoff()?).ok_or("draft")?.restore_value;
    assert_eq!(restored, Some(ParameterValue::new(1300.)?));
    assert_eq!(state.waiting.get(), Some(preview));
    assert_eq!(state.warning.get()?, "");
    Ok(())
}

#[test]
fn an_installed_update_is_current_only_when_it_sounds_like_the_project() -> TestResult {
    let mut song = Song::connection_lab()?;
    let installed = song.core.snapshot();
    let renamed = rename(&mut song)?;
    let changed = write(&mut song, "/cutoff", "1300")?;
    for (latest, synced, message) in [
        (&renamed, &renamed, true),
        // The newer edit is still on its way, so the message stays.
        (&changed, &installed, false),
    ] {
        let rig = Rig::new(&installed, source(&installed), false)?;
        let state = rig.state();
        *state.snapshot.borrow_mut() = latest.clone();
        state.live.set("Updating arrangement".into())?;
        if !message {
            updates(&rig)?.push(latest.clone())?;
        }
        let event = Event::ArrangementUpdated(installed.clone(), BTreeSet::new(), None);
        rig.send(event)?;
        let ordinal = synced.revision().ordinal().as_u64();
        assert_eq!(state.arrangement_synced_ordinal.get(), ordinal);
        assert_eq!(
            updates(&rig)?.latest_ordinal(),
            latest.revision().ordinal().as_u64()
        );
        assert_eq!(rig.running(), Some(installed.revision()));
        assert_eq!(
            state.live.get()?,
            if message {
                format!("Arrangement · revision {ordinal}")
            } else {
                "Updating arrangement".to_owned()
            }
        );
    }
    Ok(())
}

#[test]
fn a_refused_live_edit_compiles_the_latest_project() -> TestResult {
    let mut song = arranged()?;
    let before = song.core.snapshot();
    let latest = rename(&mut song)?;
    let rig = Rig::new(&before, source(&before), false)?;
    let state = rig.state();
    *state.snapshot.borrow_mut() = latest.clone();
    state.arrangement_synced_ordinal.set(9);
    let commit = rig.publish(Phase::Committed, 700.)?.id;
    let entry = (commit, before.clone());
    state.pending_committed.borrow_mut().push_back(entry);
    state.waiting.set(Some((commit, Phase::Committed)));
    rig.send(Event::ArrangementLiveRejected(before.revision()))?;
    assert_eq!(pushed(&rig)?, Some(latest.revision()));
    assert_eq!(state.arrangement_synced_ordinal.get(), 0);
    assert!(state.pending_committed.borrow().is_empty());
    assert_eq!(state.waiting.get(), None);
    assert_eq!(state.live.get()?, "Updating arrangement");
    assert_eq!(state.warning.get()?, "");
    // A preview that waits belongs to a gesture that goes on.
    let preview = (rig.publish(Phase::Preview, 700.)?.id, Phase::Preview);
    state.waiting.set(Some(preview));
    rig.send(Event::ArrangementLiveRejected(before.revision()))?;
    assert_eq!(state.waiting.get(), Some(preview));
    // A failed queue is reported.
    let shared = match &rig.press.source {
        Source::Arrangement { updates, .. } => updates.clone(),
        _ => return Err("arrangement".into()),
    };
    let poisoned = std::thread::spawn(move || {
        let _held = shared.pending.lock();
        std::panic::resume_unwind(Box::new(()));
    });
    assert!(poisoned.join().is_err());
    rig.send(Event::ArrangementLiveRejected(before.revision()))?;
    assert_eq!(
        state.warning.get()?,
        "Edit pending · Previous mix continues · Playback update queue unavailable"
    );
    Ok(())
}

#[test]
fn a_refused_live_edit_only_warns_when_the_project_cannot_be_arranged() -> TestResult {
    let mut waltz = arranged()?.core.snapshot().document().candidate();
    waltz.transport.default_meter.numerator = 3.try_into()?;
    // The first project has no clips, the second is not in 4/4.
    for song in [crate::app::arrangement::lab()?, Song::of(waltz)?] {
        let snapshot = song.core.snapshot();
        let rig = Rig::new(&snapshot, source(&snapshot), false)?;
        rig.send(Event::ArrangementLiveRejected(snapshot.revision()))?;
        assert_eq!(pushed(&rig)?, None);
        assert_eq!(rig.state().live.get()?, "");
        assert_eq!(
            rig.state().warning.get()?,
            "Edit pending · Previous mix continues · Live parameter update rejected"
        );
    }
    Ok(())
}

#[test]
fn warnings_keep_playing_and_ends_stop() -> TestResult {
    let snapshot = Song::connection_lab()?.core.snapshot();
    for (event, message) in [
        (Event::Finished, "Arrangement finished"),
        (
            Event::Failed("no route".into()),
            "Cannot play arrangement · Playback stopped · no route",
        ),
    ] {
        let rig = Rig::new(&snapshot, source(&snapshot), false)?;
        rig.play(&snapshot)?;
        rig.state().live.set("Updating arrangement".into())?;
        rig.send(Event::ArrangementWarning("Edit pending · no route".into()))?;
        assert_eq!(rig.state().live.get()?, "");
        assert_eq!(
            rig.state().warning.get()?,
            "Previous mix continues · Edit pending · no route"
        );
        // Reports for notes do not concern the arrangement.
        rig.send(Event::Silent)?;
        rig.send(Event::TailLimit)?;
        rig.send(Event::Released(true))?;
        rig.send(Event::Bar(snapshot.revision(), Some("Bar".into())))?;
        assert!(!rig.ended()?);
        assert_eq!(
            rig.state().warning.get()?,
            "Previous mix continues · Edit pending · no route"
        );
        assert_eq!(rig.state().status.get()?, "Before");
        rig.send(event)?;
        assert!(rig.ended()?);
        assert_eq!(rig.state().warning.get()?, "");
        assert_eq!(rig.state().status.get()?, message);
    }
    Ok(())
}

#[test]
fn typed_audition_explains_the_transport_conflict() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    let message = rig._ui.signal(String::new());
    let target = rig._ui.signal(Some(instrument()?));
    let mut keys = crate::app::keyboard::Gesture::default();
    keys.press(
        &rig.controller,
        &target.read_only(),
        &message,
        pert_ui::KeyCode::KeyZ,
        MidiNote::C4,
        None,
    )?;
    assert!(message.get()?.contains("Stop pattern or arrangement"));
    assert!(rig.controller.playing_arrangement());
    Ok(())
}
