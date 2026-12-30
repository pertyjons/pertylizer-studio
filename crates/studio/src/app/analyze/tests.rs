use super::*;
use perty_render::owned_patch::jobs::audition::CutoffControls;

/// A short silent capture to play.
pub(in crate::app) fn excerpt() -> Result<Excerpt, Error> {
    let clip = Arc::new(Clip {
        sample: None,
        song: None,
        loop_range: None,
        sample_revision: None,
        mono: false,
        receipt: None,
        rate: DeviceSampleRate::DVD_QUALITY,
        label: "Silence".into(),
        samples: vec![[0.; 2]; 480],
        state: Phase::Held,
        source: None,
        missed: FrameCount::ZERO,
        truncated: false,
    });
    clip.excerpt("0", "")
}

#[test]
fn observed_channel_keeps_audio_and_marks_overflow() -> Result<(), Error> {
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let i = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id.as_u64() == 23)
        .ok_or("instrument")?;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let prepare = || {
        Audition::prepare(
            &snapshot,
            i.id,
            perty_core::midi::MidiNote::A4,
            rate,
            CutoffControls::Available,
        )
    };
    let mut plain = prepare()?;
    let mut measured = prepare()?;
    let input = Input {
        arming: Arming::default(),
        pending: Arc::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        thread: Arc::default(),
    };
    let mut clock = input
        .key(
            &mut measured,
            rate,
            i.channel.id,
            perty_core::midi::MidiNote::A4,
            true,
            "Fixture".into(),
        )
        .ok_or("failed telemetry")?;
    let mut feed = input.pending.lock().unwrap().take().ok_or("feed")??;
    plain.press()?;
    measured.press()?;
    for block in 0..60 {
        let mut a = [0.; 512];
        let mut b = [0.; 512];
        plain.render(&mut a)?;
        measured.render(&mut b)?;
        assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits));
        if block < 16 {
            assert!(!feed.poll());
        }
    }
    clock.advance(FrameCount::new(4096), FrameCount::ZERO, false);
    let frozen = feed.clip(false).ok_or("history")?;
    assert!(frozen.samples.iter().any(|s| s[0] != 0.));
    clock.advance(FrameCount::ZERO, FrameCount::new(256), false);
    assert_eq!(
        feed.clip(false).ok_or("playout")?.samples.len() + 256,
        frozen.samples.len()
    );
    feed.poll();
    clock.finish();
    drop(clock);
    assert!(feed.poll());
    let held = feed.clip(true).ok_or("held")?;
    assert_eq!(held.state, Phase::Held);
    assert!(held.missed.as_u64() > 0);
    assert_eq!(frozen.missed, FrameCount::ZERO);
    let view = plots::build(held, &Settings::default())?;
    assert_eq!(view.scenes.len(), 2);

    // Silence after a sound is left out, but a control signal has the value 0.
    let sound = feed.clip(true).ok_or("sound")?.samples.len();
    let shown = feed.history.len();
    feed.history
        .iter_mut()
        .skip(shown / 2)
        .for_each(|frame| *frame = [0.; 2]);
    assert!(feed.clip(true).ok_or("sound")?.samples.len() < sound);
    feed.target = ObservationTarget::ModGridSignal {
        node: perty_project::identity::NodeId::try_from(1)?,
        output: perty_project::values::PortKey::try_from("out".to_owned())?,
        track: None,
    };
    let control = feed.clip(true).ok_or("control")?;
    assert_eq!(
        control.samples.len(),
        shown.min(feed.capacity.as_usize().ok_or("size")?)
    );
    assert_eq!(control.samples.last(), Some(&[0.; 2]));
    feed.history.iter_mut().for_each(|frame| *frame = [0.; 2]);
    assert_eq!(feed.clip(true).ok_or("zero")?.state, Phase::Held);
    measured.interrupt()?;
    plain.interrupt()?;
    Ok(())
}

#[test]
fn identical_reference_and_opposite_channels() -> Result<(), Error> {
    let clip = Arc::new(Clip {
        sample: None,
        song: None,
        loop_range: None,
        sample_revision: None,
        mono: false,
        receipt: None,
        rate: DeviceSampleRate::DVD_QUALITY,
        label: "Tone".into(),
        samples: (0..2048_u16)
            .map(|i| {
                let v = (f32::from(i) * std::f32::consts::TAU / 48.).sin();
                [v, -v]
            })
            .collect(),
        state: Phase::Held,
        source: None,
        truncated: false,
        missed: FrameCount::ZERO,
    });
    let settings = Settings {
        pinned_channel: Channel::Side,
        channel: Channel::Side,
        reference: Some(clip.clone()),
        delta: true,
        ..Settings::default()
    };
    let view = plots::build(clip.clone(), &settings)?;
    let delta = |v: &View| {
        v.scenes[1]
            .primitives
            .iter()
            .filter_map(|p| match p {
                VizPrimitive::Polyline {
                    role: VizRole::DeltaTrace,
                    points,
                    ..
                } => Some(points.clone()),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>()
    };
    let points = delta(&view);
    assert!(!points.is_empty());
    assert!(points.iter().all(|p| (p.y - 0.5).abs() < 0.0001));
    let mid = plots::build(
        clip,
        &Settings {
            pinned_channel: Channel::Mid,
            channel: Channel::Mid,
            ..settings
        },
    )?;
    assert!(delta(&mid).is_empty());
    Ok(())
}

#[test]
fn freeze_keeps_the_view_while_another_note_arrives() -> Result<(), Error> {
    let mut ui = crate::test_runtime();
    let (editor, input) = Editor::new(&ui)?;
    input.enabled.store(true, Ordering::Release);
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let i = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.id.as_u64() == 23)
        .ok_or("instrument")?;
    let play = |name: &str| -> Result<(), Error> {
        let rate = DeviceSampleRate::DVD_QUALITY;
        let mut plan = Audition::prepare(
            &snapshot,
            i.id,
            perty_core::midi::MidiNote::A4,
            rate,
            CutoffControls::Available,
        )?;
        let clock = input
            .key(
                &mut plan,
                rate,
                i.channel.id,
                perty_core::midi::MidiNote::A4,
                true,
                name.into(),
            )
            .ok_or("clock")?;
        plan.press()?;
        for _ in 0..10 {
            plan.render(&mut [0.; 512])?;
        }
        clock.finish();
        drop(clock);
        plan.interrupt()?;
        Ok(())
    };
    let mut wait = |label: &str| -> Result<Frame, Error> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            pert_ui::testing::Driver::new(&mut ui).settle()?;
            let frame = editor.frame.get()?;
            if frame.0.status.contains(label) {
                return Ok(frame);
            }
            if Instant::now() > deadline {
                return Err(format!("Expected {label}, got {}", frame.0.status).into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    play("first")?;
    let held = wait("Held · first")?;
    editor.actions.send(Action::Freeze(held.0.clip.clone()))?;
    wait("Freeze · first")?;
    play("second")?;
    editor.actions.send(Action::Channel(Channel::Left))?;
    assert_eq!(
        wait("Freeze · first")?.0.clip.as_ref().unwrap().label,
        "first"
    );
    editor.actions.send(Action::Freeze(None))?;
    wait("Held · second")?;
    Ok(())
}

#[test]
fn start_preserves_a_short_impulse() -> Result<(), Error> {
    let mut samples = vec![[0.; 2]; 100];
    samples[0] = [1., 1.];
    let clip = Arc::new(Clip {
        sample: None,
        song: None,
        loop_range: None,
        sample_revision: None,
        mono: false,
        receipt: None,
        rate: DeviceSampleRate::DVD_QUALITY,
        label: "Impulse".into(),
        samples,
        state: Phase::Held,
        source: None,
        truncated: false,
        missed: FrameCount::ZERO,
    });
    let view = plots::build(
        clip,
        &Settings {
            position: Position::Start,
            ..Settings::default()
        },
    )?;
    assert!(view.scenes[0].primitives.iter().any(
        |p| matches!(p,VizPrimitive::Polyline{points,..} if points.first().is_some_and(|p|p.y<0.1))
    ));
    Ok(())
}

#[test]
fn transport_switches_physical_channels_without_alias_rows() -> Result<(), Error> {
    use perty_render::owned_patch::jobs::{ArrangementPlayback, PatternLoopPlayback};
    let song = crate::app::tracker_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let rate = DeviceSampleRate::DVD_QUALITY;
    let input = Input {
        arming: Arming::default(),
        pending: Arc::default(),
        enabled: Arc::new(AtomicBool::new(true)),
        thread: Arc::default(),
    };
    let mut pattern = PatternLoopPlayback::prepare_pattern(
        &snapshot,
        data.patterns[0].id,
        data.instruments[0].id,
        rate,
    )?;
    let mut clock = input
        .transport(&mut pattern, rate, "Pattern")
        .ok_or("pattern tap")?;
    let mut feed = input.pending.lock().unwrap().take().ok_or("pattern")??;
    for _ in 0..5 {
        let _progress = pattern.render(&mut [0.; 512])?;
        clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
        feed.poll();
    }
    assert!(
        feed.clip(false)
            .ok_or("pattern frames")?
            .label
            .contains("Master")
    );
    pattern.interrupt()?;
    drop(clock);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/echoing.ptz.zip");
    let song = crate::song::Song::open_native(&path).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let mut song = ArrangementPlayback::prepare(&snapshot, rate)?;
    let selected = song
        .observation()
        .targets()
        .find(|(t, _)| matches!(t, ObservationTarget::InstrumentChannel { .. }))
        .ok_or("channel")?
        .0
        .clone();
    let (tx, _rx) = mpsc::sync_channel(1);
    input.arming.select(&tx, &input.enabled, selected.clone())?;
    let mut clock = input
        .transport(&mut song, rate, "Arrangement")
        .ok_or("arrangement tap")?;
    let mut feed = input
        .pending
        .lock()
        .unwrap()
        .take()
        .ok_or("arrangement")??;
    for _ in 0..5 {
        let _progress = song.render(&mut [0.; 512], false)?;
        clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
        feed.poll();
    }
    let initial = feed.clip(false).ok_or("armed channel")?;
    assert_eq!(initial.source.as_ref().unwrap().target, selected);
    let choices: Vec<_> = (feed.sources().into_iter())
        .map(|source| (source.target, source.name))
        .collect();
    // Sources carry the project's names, not its numbers.
    for instrument in &snapshot.document().data().instruments {
        let channel = instrument.channel.id;
        let target = ObservationTarget::InstrumentChannel { channel };
        if let Some((_, name)) = choices.iter().find(|(t, _)| *t == target) {
            let expected = format!("Channel · {}", instrument.name);
            assert!(name.starts_with(&expected), "{name}");
        }
        let voice = choices.iter().find(|(t, _)| {
            matches!(t, ObservationTarget::InstrumentVoiceOutput { instrument: id, .. }
                if *id == instrument.id)
        });
        if let Some((_, name)) = voice {
            assert!(name.starts_with(&instrument.name), "{name}");
        }
    }
    assert!(
        choices
            .iter()
            .all(|(t, _)| !matches!(t, ObservationTarget::TrackChannel { .. }))
    );
    let channel = choices
        .iter()
        .find(|(t, _)| matches!(t, ObservationTarget::InstrumentChannel { .. }))
        .ok_or("channel")?
        .0
        .clone();
    let voice = choices
        .iter()
        .find(|(t, _)| matches!(t, ObservationTarget::InstrumentVoiceOutput { .. }))
        .ok_or("voice")?
        .0
        .clone();
    for target in [
        voice.clone(),
        channel,
        ObservationTarget::MasterBus {
            bus: snapshot.document().data().master.id,
        },
    ] {
        feed.select(target.clone())?;
        assert!(feed.clip(false).is_none());
        for _ in 0..5 {
            let _progress = song.render(&mut [0.; 512], false)?;
            clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
            feed.poll();
        }
        let clip = feed.clip(false).ok_or("source")?;
        assert_eq!(clip.source.as_ref().unwrap().target, target);
    }
    // Leave unread frames on both sides of the discontinuity.
    let _before = song.render(&mut [0.; 512], false)?;
    let origin = song.observation_origin();
    song.seek(perty_project::automation::SongTick::new(0))?;
    let _after = song.render(&mut [0.; 512], false)?;
    assert_ne!(origin, song.observation_origin());
    clock.advance(FrameCount::new(512), FrameCount::ZERO, false);
    clock.discontinuity();
    assert!(feed.reconcile()?);
    assert!(feed.clip(false).is_none());
    feed.poll();
    assert!(feed.clip(false).is_none());
    use perty_render::owned_patch::jobs::{
        PreparedArrangementProgram, ReplaceCompiledAttempt, ReplacementStatus,
    };
    let compiled = PreparedArrangementProgram::compile(&snapshot, rate)?;
    let mut next = Some(Replacement::prepare(&compiled));
    assert!(matches!(
        song.replace_running_compiled(compiled, &Default::default())?,
        ReplaceCompiledAttempt::Queued
    ));
    for _ in 0..64 {
        let result = song.render(&mut [0.; 512], false)?;
        clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
        if let Some(event) = result.replacement {
            assert_eq!(event, ReplacementStatus::Installed);
            clock.replacement(&mut next);
            assert!(feed.reconcile()?);
            assert!(feed.lost.is_none());
            break;
        }
    }
    assert!(next.is_none());
    let _new = song.render(&mut [0.; 512], false)?;
    clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
    feed.poll();
    assert!(feed.clip(false).is_some());
    // A monitor ID can be reused with a different input after a swap.
    feed.select(voice.clone())?;
    let compiled = PreparedArrangementProgram::compile(&snapshot, rate)?;
    let mut pending = Some(Replacement::prepare(&compiled));
    assert!(matches!(
        song.replace_running_compiled(compiled, &Default::default())?,
        ReplaceCompiledAttempt::Queued
    ));
    for _ in 0..64 {
        let result = song.render(&mut [0.; 512], false)?;
        clock.advance(FrameCount::new(256), FrameCount::ZERO, false);
        if result.replacement == Some(ReplacementStatus::Installed) {
            clock.replacement(&mut pending);
            assert!(feed.reconcile()?);
            assert!(feed.lost.is_some());
            assert!(feed.clip(false).is_none());
            feed.select(voice)?;
            assert!(feed.lost.is_none());
            break;
        }
    }
    assert!(pending.is_none());
    song.stop()?;
    Ok(())
}

impl Editor {
    pub(in crate::app) fn monitoring(ui: &Runtime) -> Result<(Self, Input), RuntimeError> {
        let (editor, input) = Self::new(ui)?;
        input.enabled.store(true, Ordering::Release);
        Ok((editor, input))
    }
}

#[test]
fn monitor_buttons_drive_the_shared_analyze_frame() -> Result<(), Error> {
    use pert_ui::testing::Driver;
    use perty_engine::plan::VoiceInstanceIndex;
    let mut ui = crate::test_runtime();
    ui.set_viewport(pert_ui::Viewport::new(500., 500., 1.)?)?;
    let (editor, input) = Editor::new(&ui)?;
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let owner = std::rc::Rc::new(std::cell::RefCell::new(song));
    let nav =
        crate::app::workspace::Navigation::new(&ui, &owner, crate::icons::Icons::register(&ui)?)?;
    let instrument = &snapshot.document().data().instruments[0];
    let target = ObservationTarget::InstrumentVoiceOutput {
        instrument: instrument.id,
        instance: VoiceInstanceIndex::FIRST,
    };
    let root = ui.mount_tree(editor.card(&ui, &nav, target.clone(), false)?)?;
    Driver::new(&mut ui).settle()?;
    let click = |ui: &mut Runtime, key: &str| -> Result<(), Error> {
        let id = ui.find_descendant(&root, key)?.ok_or("button")?;
        let mut driver = Driver::new(ui);
        driver.click(&id)?;
        driver.settle()?;
        Ok(())
    };
    click(&mut ui, "monitor-live")?;
    let rate = DeviceSampleRate::DVD_QUALITY;
    let note = perty_core::midi::MidiNote::A4;
    let mut plan = Audition::prepare(
        &snapshot,
        instrument.id,
        note,
        rate,
        CutoffControls::Available,
    )?;
    let clock = input
        .key(
            &mut plan,
            rate,
            instrument.channel.id,
            note,
            true,
            "test".into(),
        )
        .ok_or("armed")?;
    plan.press()?;
    for _ in 0..10 {
        plan.render(&mut [0.; 512])?;
    }
    clock.finish();
    drop(clock);
    plan.interrupt()?;
    let wait = |ui: &mut Runtime, phase: &str| -> Result<Frame, Error> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            Driver::new(ui).settle()?;
            let frame = editor.frame.get()?;
            if frame.0.status.contains(phase) {
                return Ok(frame);
            }
            if Instant::now() > deadline {
                return Err(frame.0.status.clone().into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let held = wait(&mut ui, "Held")?;
    let clip = held.0.clip.as_ref().ok_or("clip")?;
    assert_eq!(clip.source.as_ref().ok_or("source")?.target, target);
    click(&mut ui, "monitor-mode")?;
    assert!(editor.mode(&ui, &target, false).get()?);
    click(&mut ui, "monitor-freeze")?;
    let frozen = wait(&mut ui, "Freeze")?;
    assert!(Arc::ptr_eq(clip, frozen.0.clip.as_ref().ok_or("freeze")?));
    assert_eq!(
        owner.borrow().core.snapshot().revision(),
        snapshot.revision()
    );
    Ok(())
}
