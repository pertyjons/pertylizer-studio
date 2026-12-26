mod receive;
use super::*;

#[test]
fn mixer_peaks_validate_samples_and_hold_stereo_maxima() {
    let mut peaks = Peaks::measure(&[[-1., 0.], [0.5, 0.]]).unwrap();
    assert_eq!(peaks.dbfs(), [Some(Decibels::new(0.).unwrap()), None]);
    peaks.include(Peaks::measure(&[[0., -1.]]).unwrap());
    assert_eq!(peaks.dbfs(), [Some(Decibels::new(0.).unwrap()); 2]);
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(Peaks::measure(&[[0., value]]).is_err());
    }
}
#[test]
fn arrangement_refusals_precede_output_setup() -> Result<(), Box<dyn std::error::Error>> {
    use perty_project::{
        identity::{ClipId, PlacementId, TrackId},
        timeline::{AutomationPlacement, LoopMode, Placement},
        transport::TransportLoop,
    };
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let mut data = song.core.snapshot().document().data().clone();
    data.placements = vec![Placement::Automation(AutomationPlacement {
        id: PlacementId::try_from(1)?,
        clip: ClipId::try_from(1)?,
        track: TrackId::try_from(1)?,
        start: SongTick::new(0),
        length_override: None,
        loop_mode: LoopMode::Clip,
        node_bindings: vec![],
    })];
    let region = TransportLoop {
        start: SongTick::new(0),
        end: SongTick::new(960),
        enabled: true,
    };
    data.transport.loop_region = Some(region);
    assert!(arrangement_refusal(&data).is_some_and(|s| s.contains("loop regions")));
    data.transport.loop_region = Some(TransportLoop {
        enabled: false,
        ..region
    });
    assert!(arrangement_refusal(&data).is_some_and(|s| s.contains("automation placements")));
    Ok(())
}

#[test]
fn retriggers_check_output_identity_and_count_only_new_underruns()
-> Result<(), Box<dyn std::error::Error>> {
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let instrument = InstrumentId::try_from(23)?;
    let note = MidiNote::new(69)?;
    let gate = Arc::new(output::Gate::default());
    let make = |output: Option<Arc<output::Gate>>| Press {
        missing_at_press: output
            .as_ref()
            .map_or(FrameCount::ZERO, |gate| gate.missing()),
        output,
        keys: Default::default(),
        source: Source::Key(instrument, note),
        revision: song.core.snapshot().revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    };
    let first = make(Some(gate.clone()));
    gate.start(output::Generation::FIRST);
    gate.fill(&mut [0.; 16], || None);
    let next = make(Some(gate.clone()));
    assert!(first.same_output(&next));
    assert!(!first.same_output(&make(None)));
    assert!(!first.same_output(&make(Some(Arc::default()))));
    assert!(make(None).same_output(&make(None)));
    assert!(first.diagnostic(String::new()).contains("8 missing"));
    assert_eq!(next.diagnostic("Ok".into()), "Ok");
    gate.fill(&mut [0.; 4], || None);
    assert!(next.diagnostic(String::new()).contains("2 missing"));

    let ui = crate::test_runtime();
    let controller = Controller::new(
        &ui,
        song.core.snapshot(),
        &crate::console::Console::new(&ui),
    )?;
    let active = Arc::new(next);
    active.release.store(true, Ordering::Release);
    controller.state.current.replace(Some(active.clone()));
    controller.state.settled.set(true);
    gate.fault();
    assert!(!controller.press(instrument, note)?);
    controller.state.receive(Report {
        press: active,
        event: Event::Failed("device removed".into()),
    })?;
    let status = controller.status().get()?;
    assert!(status.contains("device removed") && status.contains("2 missing"));
    Ok(())
}

#[test]
fn live_underruns_surface_during_arrangement_playback_and_reset_on_retrigger()
-> Result<(), Box<dyn std::error::Error>> {
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let ui = crate::test_runtime();
    let console = crate::console::Console::new(&ui);
    let controller = Controller::new(&ui, snapshot.clone(), &console)?;
    let gate = Arc::new(output::Gate::default());
    let press = Arc::new(Press {
        missing_at_press: gate.missing(),
        output: Some(gate.clone()),
        keys: Default::default(),
        source: Source::Arrangement {
            repeat: AtomicBool::new(false),
            seek: Default::default(),
            updates: Arc::new(ArrangementUpdates::new(snapshot.revision())),
        },
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    controller.state.current.replace(Some(press.clone()));
    controller.state.receive(Report {
        press: press.clone(),
        event: Event::ArrangementPrepared(
            perty_core::DeviceSampleRate::DVD_QUALITY,
            BTreeSet::new(),
            None,
        ),
    })?;
    assert!(!controller.status().get()?.contains("Audio underrun"));

    // Simulate an empty ring for exactly 48,000 stereo frames (1 second at 48 kHz).
    gate.start(output::Generation::FIRST);
    let mut silence = vec![0.0_f32; 48_000 * 2];
    gate.fill(&mut silence, || None);
    assert_eq!(press.missed(), FrameCount::new(48_000));

    // Ordinary position ticks immediately surface missing frames without stopping playback.
    controller.state.receive(Report {
        press: press.clone(),
        event: Event::Position(SongTick::new(960), Peaks::default()),
    })?;
    let pos_status = controller.status().get()?;
    assert!(pos_status.contains("Audio underrun"), "{pos_status}");
    assert!(pos_status.contains("48000 missing frames"), "{pos_status}");
    assert!(controller.playing_arrangement());

    // Detailed throughput report upgrades the live diagnostic with budget ratio and rate.
    controller.state.receive(Report {
        press: press.clone(),
        event: Event::Underrun(UnderrunReport {
            missing: press.missed(),
            active: Some(ActiveUnderrun {
                missing_per_second: FrameCount::new(44_500),
                render_budget: Some(RenderBudgetTenths::new(138)),
            }),
        }),
    })?;
    let detailed = controller.status().get()?;
    assert!(detailed.contains("13.8× budget"), "{detailed}");
    assert!(detailed.contains("44500 missing frames/s"), "{detailed}");
    assert!(controller.playing_arrangement());

    // Scheduling-stall underruns with a 0.0x measured render budget preserve the rate.
    controller.state.receive(Report {
        press: press.clone(),
        event: Event::Underrun(UnderrunReport {
            missing: press.missed(),
            active: Some(ActiveUnderrun {
                missing_per_second: FrameCount::new(4_800),
                render_budget: Some(RenderBudgetTenths::new(0)),
            }),
        }),
    })?;
    let stall = controller.status().get()?;
    assert!(stall.contains("0.0× budget"), "{stall}");
    assert!(stall.contains("4800 missing frames/s"), "{stall}");

    // Stopping and starting a fresh press starts from a clean baseline without old underruns.
    controller.stop()?;
    assert!(!controller.state.underrun.get()?.contains("Audio underrun"));
    let next = Press {
        missing_at_press: gate.missing(),
        output: Some(gate),
        keys: Default::default(),
        source: Source::Arrangement {
            repeat: AtomicBool::new(false),
            seek: Default::default(),
            updates: Arc::new(ArrangementUpdates::new(snapshot.revision())),
        },
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    };
    assert_eq!(next.missed(), FrameCount::ZERO);
    Ok(())
}

#[test]
fn repeated_cutoff_values_require_a_fresh_receipt() -> Result<(), Box<dyn std::error::Error>> {
    let ui = crate::test_runtime();
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let controller = Controller::new(
        &ui,
        song.core.snapshot(),
        &crate::console::Console::new(&ui),
    )?;
    let state = &controller.state;
    let revision = song.core.snapshot().revision();
    let press = Arc::new(Press {
        missing_at_press: FrameCount::ZERO,
        output: None,
        keys: Default::default(),
        source: Source::Key(InstrumentId::try_from(23)?, MidiNote::new(69)?),
        revision,
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    state.current.replace(Some(press.clone()));
    for phase in [live_edit::Phase::Preview, live_edit::Phase::Restored] {
        let filter_target =
            LiveParameterTarget::filter_cutoff(perty_project::identity::NodeId::try_from(43)?);
        let edit = live_edit::Edit {
            phase,
            revision,
            target: filter_target.clone(),
            value: perty_render::owned_patch::jobs::ParameterValue::new(700.)?,
        };
        let first = press.controls.publish(edit.clone())?;
        assert!(press.controls.acknowledge(first)?);
        press.controls.publish(live_edit::Edit {
            phase: live_edit::Phase::Preview,
            value: perty_render::owned_patch::jobs::ParameterValue::new(900.)?,
            ..edit.clone()
        })?;
        let last = press.controls.publish(edit)?;
        state.waiting.set(Some((last.id, last.edit.phase)));
        let applied = || {
            state.receive(Report {
                press: press.clone(),
                event: Event::Applied,
            })
        };
        applied()?;
        assert_eq!(state.waiting.get(), Some((last.id, last.edit.phase)));
        assert!(press.controls.acknowledge(last)?);
        applied()?;
        assert_eq!(state.waiting.get(), None);
    }
    Ok(())
}

#[test]
fn stale_failure_cannot_clear_a_new_latch() -> Result<(), Box<dyn std::error::Error>> {
    let mut ui = crate::test_runtime();
    let song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let controller = Controller::new(
        &ui,
        song.core.snapshot(),
        &crate::console::Console::new(&ui),
    )?;
    let state = &controller.state;
    let instrument = InstrumentId::try_from(23)?;
    let note = MidiNote::new(69)?;
    assert!(controller.press(instrument, note)?);
    let old = state.current.borrow().clone().ok_or("missing request")?;
    assert!(!controller.press(InstrumentId::try_from(24)?, note)?);
    state.hold.set(true)?;
    controller.hold_changed(true)?;
    state.hold.set(false)?;
    controller.hold_changed(false)?;
    assert!(!old.released());
    state.hold.set(true)?;
    controller.pointer_up()?;
    assert!(old.released());
    assert!(!controller.press(instrument, note)?);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while state.current.borrow().is_some() {
        assert!(std::time::Instant::now() < deadline);
        pert_ui::testing::Driver::new(&mut ui).settle()?;
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(!old.stopped());
    state.hold.set(true)?;
    controller.changed(&song.core.snapshot())?;
    assert!(state.hold.get()?);
    assert!(controller.press(instrument, note)?);
    controller.pointer_up()?;
    let preparing = state.status.get()?;
    let revision = song.core.snapshot().revision();
    let edit = live_edit::Edit {
        phase: live_edit::Phase::Committed,
        revision,
        target: LiveParameterTarget::filter_cutoff(perty_project::identity::NodeId::try_from(43)?),
        value: perty_render::owned_patch::jobs::ParameterValue::new(700.)?,
    };
    let publication = old.controls.publish(edit)?;
    let pub_id = publication.id;
    state
        .waiting
        .set(Some((pub_id, live_edit::Phase::Committed)));
    assert!(old.controls.acknowledge(publication)?);
    for event in [
        Event::Applied,
        Event::Released(true),
        Event::Finished,
        Event::TailLimit,
        Event::Failed("late error".into()),
    ] {
        state.receive(Report {
            press: old.clone(),
            event,
        })?;
    }
    assert!(state.hold.get()?);
    assert_eq!(state.status.get()?, preparing);
    assert_eq!(
        state.waiting.get(),
        Some((pub_id, live_edit::Phase::Committed))
    );
    assert_eq!(controller.held(), Some((instrument, note)));
    let active = state.current.borrow().clone().ok_or("new request")?;
    controller.stop()?;
    assert!(active.stopped());
    Ok(())
}

#[test]
fn samples_retrigger_with_a_fresh_output_only_after_enqueue()
-> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/examples/native-projects/echoing.ptz.zip");
    let song = crate::song::Song::open_native(&path).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let data = snapshot.document().data();
    let zone = data
        .sampling
        .maps()
        .iter()
        .flat_map(|m| m.zones())
        .next()
        .ok_or("zone")?;
    let preview = || {
        crate::app::samples::Preview::new(
            zone.sample(),
            zone.settings(),
            zone.settings().root_key(),
        )
    };
    let ui = crate::test_runtime();
    let mut controller =
        Controller::new(&ui, snapshot.clone(), &crate::console::Console::new(&ui))?;
    // Hold requests in the test so no device opens and queue pressure is deterministic.
    let (tx, rx) = mpsc::sync_channel(1);
    Rc::get_mut(&mut controller)
        .ok_or("shared controller")?
        .requests = tx;
    controller.audio().set(true)?;
    assert!(controller.sample(preview())?);
    assert!(!controller.sample(preview())?);
    let first = rx.try_recv()?.press;
    assert!(!first.stopped());
    assert!(!first.output.as_ref().ok_or("first gate")?.cancelled());
    assert!(controller.sample(preview())?);
    let second = rx.try_recv()?.press;
    assert!(first.stopped());
    assert!(first.output.as_ref().ok_or("first gate")?.cancelled());
    assert!(!second.same_output(&first));
    assert!(!second.output.as_ref().ok_or("second gate")?.cancelled());
    controller.state.receive(Report {
        press: first,
        event: Event::Finished,
    })?;
    assert!(controller.status().get()?.contains("Playing sample"));
    let instrument = data.instruments.first().ok_or("instrument")?.id;
    assert!(controller.press(instrument, MidiNote::A4)?);
    let key = rx.try_recv()?.press;
    assert!(second.stopped());
    assert!(!key.same_output(&second));
    assert_eq!(controller.held(), Some((instrument, MidiNote::A4)));
    controller.stop()?;
    assert!(key.stopped());
    Ok(())
}

#[test]
fn map_key_releases_without_keyboard_input_and_can_be_retriggered()
-> Result<(), Box<dyn std::error::Error>> {
    use perty_render::owned_patch::jobs::MidiVelocityByte;
    let song = crate::song::Song::open_native(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/examples/native-projects/echoing.ptz.zip"),
    )
    .map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let instrument = snapshot
        .document()
        .data()
        .instruments
        .iter()
        .find(|i| i.name == "spliffclap2")
        .ok_or("clap")?
        .id;
    let mut ui = crate::test_runtime();
    let controller = Controller::new(&ui, snapshot, &crate::console::Console::new(&ui))?;
    assert!(!controller.audio().get()?);
    controller.hold().set(true)?;
    for (key, expected) in [(60, "Rendering"), (61, "Released")] {
        assert!(controller.map_key(instrument, MidiNote::new(key)?, MidiVelocityByte::MAX)?);
        assert!(controller.held().is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !controller.status().get()?.contains(expected) {
            pert_ui::testing::Driver::new(&mut ui).settle()?;
            assert!(
                std::time::Instant::now() < deadline,
                "{}",
                controller.status().get()?
            );
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    let status = controller.status().get()?;
    assert!(
        status.contains("Released") && !status.contains("No signal"),
        "{status}"
    );
    controller.stop()?;
    Ok(())
}
