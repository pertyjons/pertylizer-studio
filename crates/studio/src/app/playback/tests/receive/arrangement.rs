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
            transpose: perty_core::units::Semitones::ZERO.try_into()?,
            gain: perty_core::units::Gain::UNITY.try_into()?,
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
    // This project has no clips.
    let snapshot = crate::app::arrangement::lab()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    rig.send(Event::ArrangementLiveRejected(snapshot.revision()))?;
    assert_eq!(pushed(&rig)?, None);
    assert_eq!(rig.state().live.get()?, "");
    assert_eq!(
        rig.state().warning.get()?,
        "Edit pending · Previous mix continues · Live parameter update rejected"
    );
    Ok(())
}

#[test]
fn warnings_keep_playing_and_ends_stop() -> TestResult {
    let mut song = Song::connection_lab()?;
    let snapshot = song.core.snapshot();
    let edited = write(&mut song, "/cutoff", "700")?;
    for (event, message) in [
        (
            Event::Finished,
            "Arrangement finished · Edit pending · no route",
        ),
        (
            Event::Failed("no route".into()),
            "Cannot play arrangement · Playback stopped · no route",
        ),
    ] {
        let rig = Rig::new(&snapshot, source(&snapshot), false)?;
        rig.play(&snapshot)?;
        rig.state().live.set("Updating arrangement".into())?;
        updates(&rig)?.push(edited.clone())?;
        rig.send(Event::ArrangementWarning(
            edited.revision(),
            "Edit pending · no route".into(),
        ))?;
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
    let message = rig._ui.signal(Default::default());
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

/// A window in which every reading peaks at `level`.
fn window(level: f32) -> Result<Arc<MixerLevels>, Error> {
    use perty_engine::quantities::Amplitude;
    use perty_project::identity::TrackId;
    use perty_render::owned_patch::jobs::{
        ObservationTarget,
        arrangement_playback::{MeterReading, StereoPeak},
    };
    let peak = StereoPeak::new([Some(Amplitude::new(level)?); 2]);
    let track = TrackId::try_from(1)?;
    Ok(Arc::new(MixerLevels {
        intervals: Vec::new(),
        master: peak,
        sources: BTreeMap::from([(
            ObservationTarget::TrackChannel { track },
            MeterReading {
                peak,
                tracks: Arc::from([track]),
            },
        )]),
        unavailable: None,
        master_gap: false,
    }))
}

fn master(rig: &Rig) -> Result<Option<f32>, Error> {
    let window = rig.state().meters.get()?;
    Ok(window.and_then(|w| w.levels().master.sides()[0].map(|peak| peak.as_f32())))
}

#[test]
fn a_stalled_view_keeps_the_transient_of_an_earlier_window() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    let generation = updates(&rig)?.seek_generation();
    let send = |level| -> TestResult { rig.send(Event::Meters(generation, window(level)?)) };
    // Three reports arrive before the first frame.
    for level in [0.1, 0.9, 0.2] {
        send(level)?;
    }
    let shown = rig.state().meters.get()?.ok_or("window")?;
    assert_eq!(master(&rig)?, Some(0.9));
    let levels = shown.show();
    let sides = levels.sources.values().map(|r| r.peak.sides()[0]);
    assert!(sides.map(|p| p.map(|p| p.as_f32())).eq([Some(0.9)]));
    // Once painted, the next window starts over.
    send(0.3)?;
    assert_eq!(master(&rig)?, Some(0.3));
    // A view that nobody sees does not collect the whole song, and says so.
    send(0.8)?;
    for _ in 0..18 {
        send(0.1)?;
    }
    assert_eq!(master(&rig)?, Some(0.8));
    for _ in 0..30 {
        send(0.1)?;
        let window = rig.state().meters.get()?.ok_or("window")?;
        let levels = window.levels();
        assert!(levels.master_gap && levels.unavailable.is_some());
    }
    let _seen = rig.state().meters.get()?.ok_or("window")?.show();
    send(0.1)?;
    let window = rig.state().meters.get()?.ok_or("window")?;
    assert!(!window.levels().master_gap);
    Ok(())
}

#[test]
fn a_new_plan_retires_channels_but_not_an_unseen_master_peak() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    let generation = updates(&rig)?.seek_generation();
    let install = || {
        rig.send(Event::ArrangementUpdated(
            snapshot.clone(),
            BTreeSet::new(),
            None,
        ))
    };
    rig.send(Event::Meters(generation, window(0.7)?))?;
    install()?;
    let left = rig.state().meters.get()?.ok_or("unseen peak")?;
    assert_eq!(master(&rig)?, Some(0.7));
    assert!(left.show().sources.is_empty() && left.show().unavailable.is_some());
    // What has been painted is not shown again.
    install()?;
    assert!(rig.state().meters.get()?.is_none());
    Ok(())
}

#[test]
fn readings_from_before_a_seek_are_refused() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    let rig = Rig::new(&snapshot, source(&snapshot), false)?;
    let before = updates(&rig)?.seek_generation();
    rig.send(Event::Meters(before, window(0.7)?))?;
    assert!(rig.controller.seek_song(SongTick::new(960))?);
    assert!(rig.state().meters.get()?.is_none());
    rig.send(Event::Meters(before, window(0.7)?))?;
    rig.send(Event::Position(SongTick::new(0)))?;
    assert!(rig.state().meters.get()?.is_none());
    let after = updates(&rig)?.seek_generation();
    rig.send(Event::Meters(after, window(0.2)?))?;
    assert_eq!(master(&rig)?, Some(0.2));
    Ok(())
}

#[test]
fn a_late_receipt_does_not_hide_a_plan_that_is_still_compiling() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let committed = write(&mut song, "/cutoff", "700")?;
    let structural = write(&mut song, "/cutoff", "800")?;
    for (newest, phase) in [
        (&committed, Phase::Committed),
        (&structural, Phase::Committed),
        (&structural, Phase::Preview),
        (&structural, Phase::Restored),
    ] {
        let rig = Rig::new(&before, source(&before), false)?;
        let state = rig.state();
        *state.snapshot.borrow_mut() = newest.clone();
        let ordinal = committed.revision().ordinal().as_u64();
        state.arrangement_synced_ordinal.set(ordinal);
        let updating = std::ptr::eq(newest, &structural);
        if updating {
            state.show_updating()?;
        }
        let commit = rig.publish(phase, 700.)?;
        if phase == Phase::Committed {
            let entry = (commit.id, committed.clone());
            state.pending_committed.borrow_mut().push_back(entry);
        }
        state.waiting.set(Some((commit.id, phase)));
        assert!(rig.press.controls.acknowledge(commit)?);
        rig.send(Event::Applied)?;
        // The edit itself is confirmed either way.
        assert_eq!(state.waiting.get(), None);
        if phase == Phase::Committed {
            assert_eq!(rig.running(), Some(committed.revision()));
        }
        if !updating {
            assert_eq!(state.live.get()?, "Cutoff 700 Hz applied · Filter 43");
            continue;
        }
        assert_eq!(state.live.get()?, "Updating arrangement");
        rig.press.controls.supersede_confirmed();
        rig.send(Event::ArrangementUpdated(
            structural.clone(),
            BTreeSet::new(),
            None,
        ))?;
        assert!(state.live.get()?.starts_with("Arrangement · revision"));
        assert!(!state.updating.get());
    }
    Ok(())
}

/// Plans settle in any order. Only the newest edit decides what is shown.
#[test]
fn a_refused_edit_settles_only_itself() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let first = write(&mut song, "/cutoff", "700")?;
    let second = write(&mut song, "/cutoff", "800")?;
    let third = write(&mut song, "/cutoff", "900")?;
    let rig = Rig::new(&before, source(&before), false)?;
    let state = rig.state();
    let edit = |snapshot: &ProjectSnapshot| -> TestResult {
        *state.snapshot.borrow_mut() = snapshot.clone();
        updates(&rig)?.push(snapshot.clone())?;
        Ok(state.show_updating()?)
    };
    let refuse = |snapshot: &ProjectSnapshot| {
        rig.send(Event::ArrangementWarning(
            snapshot.revision(),
            "no route".into(),
        ))
    };
    let install = |snapshot: &ProjectSnapshot, warning: Option<&str>| {
        rig.send(Event::ArrangementUpdated(
            snapshot.clone(),
            BTreeSet::new(),
            warning.map(str::to_owned),
        ))
    };
    let shown = || -> Result<_, Error> {
        Ok((
            state.live.get()?,
            state.warning.get()?,
            state.updating.get(),
        ))
    };
    let waiting = ("Updating arrangement".to_owned(), String::new(), true);
    let refused = (
        String::new(),
        "Previous mix continues · no route".to_owned(),
        false,
    );

    // An old failure arrives while a newer edit compiles.
    edit(&first)?;
    edit(&second)?;
    refuse(&first)?;
    assert_eq!(shown()?, waiting);
    // The newest edit fails before the one ahead of it is installed.
    edit(&third)?;
    refuse(&third)?;
    assert_eq!(shown()?, refused);
    // Neither an older failure nor an older plan replaces that reason.
    rig.send(Event::ArrangementWarning(second.revision(), "older".into()))?;
    assert_eq!(shown()?, refused);
    install(&second, Some("limited"))?;
    assert_eq!(shown()?, refused);
    // Sent again, the same edit is on its way once more, and then plays.
    edit(&third)?;
    let limited = (waiting.0.clone(), "limited".to_owned(), true);
    assert_eq!(shown()?, limited, "the running plan has its own warning");
    install(&second, None)?;
    assert_eq!(shown()?, waiting);
    install(&third, Some("limited"))?;
    let (live, warning, updating) = shown()?;
    assert!(live.starts_with("Arrangement · revision"));
    assert_eq!((warning.as_str(), updating), ("limited", false));
    // A plan that plays has not failed.
    refuse(&third)?;
    assert_eq!(shown()?, (live, warning, updating));
    Ok(())
}

#[test]
fn a_late_confirmation_says_nothing_after_the_newest_edit_failed() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let committed = write(&mut song, "/cutoff", "700")?;
    let failed = write(&mut song, "/cutoff", "800")?;
    for phase in [Phase::Committed, Phase::Preview, Phase::Restored] {
        let rig = Rig::new(&before, source(&before), false)?;
        let state = rig.state();
        let commit = rig.publish(Phase::Committed, 700.)?;
        let entry = (commit.id, committed.clone());
        state.pending_committed.borrow_mut().push_back(entry);
        // The rule is the same for a gesture that ended before the failure.
        state.waiting.set(Some((commit.id, phase)));
        updates(&rig)?.push(failed.clone())?;
        state.show_updating()?;
        assert!(rig.press.controls.acknowledge(commit)?);
        rig.send(Event::ArrangementWarning(
            failed.revision(),
            "no route".into(),
        ))?;
        rig.send(Event::Applied)?;
        assert_eq!(state.live.get()?, "");
        assert_eq!(state.warning.get()?, "Previous mix continues · no route");
        // The value is in the running mix all the same.
        assert_eq!(rig.running(), Some(committed.revision()));
        // Nor does a late rejection of it send the failed edit back.
        updates(&rig)?.pending.lock().map_err(|_| "updates")?.take();
        rig.send(Event::ArrangementLiveRejected(committed.revision()))?;
        assert!(
            updates(&rig)?
                .pending
                .lock()
                .map_err(|_| "updates")?
                .is_none()
        );
        assert_eq!(state.warning.get()?, "Previous mix continues · no route");
    }
    Ok(())
}

/// An undo is compiled like any edit. Until it plays, no live edit may supersede it.
#[test]
fn an_undo_on_its_way_keeps_the_project_unsynced() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let first = write(&mut song, "/cutoff", "700")?;
    let second = write(&mut song, "/cutoff", "800")?;
    let undone = write(&mut song, "/cutoff", "700")?;
    let rig = Rig::new(&before, source(&before), false)?;
    let state = rig.state();
    *state.snapshot.borrow_mut() = undone.clone();
    for snapshot in [&first, &second, &undone] {
        updates(&rig)?.push(snapshot.clone())?;
        state.show_updating()?;
    }
    let newest = undone.revision().ordinal().as_u64();
    // The first plan sounds like the project, but the second one plays after it.
    for installed in [&first, &second] {
        rig.send(Event::ArrangementUpdated(
            installed.clone(),
            BTreeSet::new(),
            None,
        ))?;
        assert_ne!(state.arrangement_synced_ordinal.get(), newest);
        assert_eq!(state.live.get()?, "Updating arrangement");
    }
    rig.send(Event::ArrangementUpdated(undone, BTreeSet::new(), None))?;
    assert_eq!(state.arrangement_synced_ordinal.get(), newest);
    assert!(state.live.get()?.starts_with("Arrangement · revision"));
    Ok(())
}

/// A rejected live edit can send the same project to the compiler twice.
#[test]
fn a_plan_installed_twice_waits_for_nothing() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let planned = write(&mut song, "/cutoff", "700")?;
    let renamed = rename(&mut song)?;
    let live = write(&mut song, "/cutoff", "800")?;
    for (latest, synced) in [(&renamed, &renamed), (&live, &planned)] {
        let rig = Rig::new(&before, source(&before), false)?;
        let state = rig.state();
        let install = || {
            rig.send(Event::ArrangementUpdated(
                planned.clone(),
                BTreeSet::new(),
                None,
            ))
        };
        *state.snapshot.borrow_mut() = planned.clone();
        updates(&rig)?.push(planned.clone())?;
        state.show_updating()?;
        install()?;
        // The project goes on without a new plan, by a new name or a live edit.
        let newest = latest.revision();
        *state.snapshot.borrow_mut() = latest.clone();
        state
            .arrangement_synced_ordinal
            .set(newest.ordinal().as_u64());
        updates(&rig)?.advance_synced_ordinal(newest);
        state.live.set("Before".into())?;
        install()?;
        assert!(!state.updating.get());
        let synced = synced.revision().ordinal().as_u64();
        assert_eq!(state.arrangement_synced_ordinal.get(), synced);
        let expected = if synced == newest.ordinal().as_u64() {
            format!("Arrangement · revision {synced}")
        } else {
            "Before".to_owned()
        };
        assert_eq!(state.live.get()?, expected);
    }
    Ok(())
}

#[test]
fn the_running_plan_outranks_older_gestures_and_rejections() -> TestResult {
    let mut song = Song::connection_lab()?;
    let before = song.core.snapshot();
    let edited = write(&mut song, "/cutoff", "700")?;
    let planned = write(&mut song, "/cutoff", "800")?;
    let later = write(&mut song, "/cutoff", "900")?;
    for phase in [Phase::Preview, Phase::Restored] {
        let rig = Rig::new(&before, source(&before), false)?;
        let state = rig.state();
        // The gesture was confirmed, but the plan is reported first. A preview made
        // while the plan compiled has the same revision.
        let gesture = rig.press.controls.publish(live_edit::Edit {
            phase,
            revision: planned.revision(),
            target: cutoff()?,
            value: ParameterValue::new(700.)?,
        })?;
        state.waiting.set(Some((gesture.id, phase)));
        assert!(rig.press.controls.acknowledge(gesture)?);
        rig.press.controls.supersede_confirmed();
        *state.snapshot.borrow_mut() = planned.clone();
        rig.send(Event::ArrangementUpdated(
            planned.clone(),
            BTreeSet::new(),
            None,
        ))?;
        let shown = state.live.get()?;
        assert!(shown.starts_with("Arrangement · revision"));
        rig.send(Event::Applied)?;
        assert_eq!(state.live.get()?, shown);
        assert_eq!(state.waiting.get(), None);
        // A gesture confirmed on the new plan is shown, although its report waits.
        let gesture = rig.publish(phase, 900.)?;
        state.waiting.set(Some((gesture.id, phase)));
        assert!(rig.press.controls.acknowledge(gesture)?);
        rig.send(Event::ArrangementUpdated(
            planned.clone(),
            BTreeSet::new(),
            None,
        ))?;
        rig.send(Event::Applied)?;
        assert!(state.live.get()?.contains("900 Hz"));
        // So is one that is read before the report of the plan.
        for (superseded, message) in [(false, "900 Hz"), (true, "Arrangement · revision")] {
            state.show_updating()?;
            let gesture = rig.publish(phase, 900.)?;
            state.waiting.set(Some((gesture.id, phase)));
            assert!(rig.press.controls.acknowledge(gesture)?);
            if superseded {
                rig.press.controls.supersede_confirmed();
            }
            rig.send(Event::Applied)?;
            assert_eq!(state.live.get()?, "Updating arrangement");
            rig.send(Event::ArrangementUpdated(
                planned.clone(),
                BTreeSet::new(),
                None,
            ))?;
            assert!(state.live.get()?.contains(message));
        }
        // A committed edit is in the plan, even if it is confirmed after it.
        state.show_updating()?;
        let commit = rig.publish(Phase::Committed, 900.)?;
        state.waiting.set(Some((commit.id, Phase::Committed)));
        assert!(rig.press.controls.acknowledge(commit)?);
        rig.send(Event::Applied)?;
        rig.send(Event::ArrangementUpdated(
            planned.clone(),
            BTreeSet::new(),
            None,
        ))?;
        assert_eq!(state.live.get()?, shown);
        state.live.set(shown.clone())?;
        // The plan already holds an edit that was made before it.
        let synced = state.arrangement_synced_ordinal.get();
        for revision in [edited.revision(), planned.revision()] {
            rig.send(Event::ArrangementLiveRejected(revision))?;
            assert_eq!(pushed(&rig)?, None);
            assert_eq!(state.arrangement_synced_ordinal.get(), synced);
            assert_eq!(state.live.get()?, shown);
        }
        // A later one is compiled as before.
        *state.snapshot.borrow_mut() = later.clone();
        rig.send(Event::ArrangementLiveRejected(later.revision()))?;
        assert_eq!(pushed(&rig)?, Some(later.revision()));
        assert_eq!(state.live.get()?, "Updating arrangement");
    }
    Ok(())
}

#[test]
fn only_a_preview_is_cancelled_by_the_end() -> TestResult {
    let snapshot = arranged()?.core.snapshot();
    for (phase, message) in [
        (Phase::Preview, "Preview cancelled"),
        (Phase::Restored, "Preview cancelled"),
        (Phase::Committed, ""),
    ] {
        let rig = Rig::new(&snapshot, source(&snapshot), false)?;
        let edit = rig.publish(phase, 700.)?;
        rig.state().waiting.set(Some((edit.id, phase)));
        rig.send(Event::Finished)?;
        assert_eq!(rig.state().live.get()?, message);
        assert_eq!(rig.state().status.get()?, "Arrangement finished");
    }
    Ok(())
}

#[test]
fn the_end_never_says_that_the_mix_continues() -> TestResult {
    let before = arranged()?.core.snapshot();
    let mut empty = before.document().candidate();
    empty.placements.clear();
    let rig = Rig::new(&before, source(&before), false)?;
    // Nothing is placed, so the rejected edit is not compiled either.
    *rig.state().snapshot.borrow_mut() = Song::of(empty)?.core.snapshot();
    rig.send(Event::ArrangementLiveRejected(before.revision()))?;
    assert!(
        rig.state()
            .warning
            .get()?
            .contains("Previous mix continues")
    );
    rig.send(Event::Finished)?;
    assert_eq!(
        rig.state().status.get()?,
        "Arrangement finished · Edit pending · Live parameter update rejected"
    );
    Ok(())
}

/// The new settings take a moment. Until then the song plays the value that was let go, and
/// the end of the drag does not put the old one back.
#[test]
fn a_dial_that_is_let_go_keeps_its_value_until_the_settings_arrive() -> TestResult {
    let mut song = arranged()?;
    song.apply(crate::app::mixer::returns::draft(
        &song.core.snapshot(),
        Some(("eq", "EQ")),
    )?)?;
    let before = song.core.snapshot();
    let node = before.document().data().returns[0].effects.nodes[0].id;
    let dial = |path: &str| LiveParameterTarget::NodeField {
        node,
        path: path.into(),
    };
    let (taken, held) = (dial("/mid_gain"), dial("/mix"));
    let rig = Rig::new(&before, source(&before), false)?;
    let state = rig.state();
    let targets = BTreeSet::from([taken.clone(), held.clone()]);
    state.available.replace(Some(targets));
    rig.draft(taken.clone(), 0.)?;
    rig.draft(held.clone(), 1.)?;

    song.write_field_json(before.revision().expected(), node, "/mid_gain", "-6")?;
    let after = song.core.snapshot();
    rig.controller.changed(&after)?;
    assert_eq!(pushed(&rig)?, Some(after.revision()));
    let left: Vec<_> = state.drafts.borrow().keys().cloned().collect();
    assert_eq!(left, [held]);
    let sent = rig.press.controls.take()?;
    assert_eq!(sent.len(), 1);
    let edit = &sent[0].edit;
    assert_eq!((&edit.target, edit.value.as_f32()), (&taken, -6.));
    assert_eq!(edit.phase, Phase::Committed);
    assert_eq!(edit.revision, after.revision());
    Ok(())
}
