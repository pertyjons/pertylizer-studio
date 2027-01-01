use super::*;
use crate::app::playback::{DEVICE_TEST, output::Gate};
use pert_ui::{Capacity, testing::Driver};
use perty_core::midi::MidiNote;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{atomic::AtomicBool, mpsc},
};

#[test]
fn released_tail_with_a_temporary_cutoff_is_not_reused() -> Result<(), Box<dyn std::error::Error>> {
    let ui = crate::test_runtime();
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let instrument = perty_project::identity::InstrumentId::try_from(23)?;
    let key = |note, revision| {
        Arc::new(Press {
            missing_at_press: perty_engine::time::FrameCount::ZERO,
            keys: Default::default(),
            output: None,
            source: Source::Key(instrument, note, None),
            revision,
            controls: live_edit::Lane::default(),
            latch: false,
            release: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            load: Default::default(),
        })
    };
    let node = perty_project::identity::NodeId::try_from(43)?;
    song.write_field_json(snapshot.revision().expected(), node, "/cutoff", "900")
        .map_err(crate::document::app_error)?;
    for end in [
        None,
        Some(live_edit::Phase::Restored),
        Some(live_edit::Phase::Committed),
    ] {
        let reports = ui.mailbox(Capacity::new(8)?, |_, _: Report| Ok(()))?;
        let press = key(MidiNote::A4, snapshot.revision());
        let mut plan = Audition::prepare(
            &snapshot,
            instrument,
            press.source.patch().ok_or("key")?.1,
            DeviceSampleRate::DVD_QUALITY,
            LiveControls::On,
        )?;
        plan.press()?;
        plan.render(&mut [0.; 480])?;
        let committed = end == Some(live_edit::Phase::Committed);
        let next_snapshot = if committed {
            song.core.snapshot()
        } else {
            snapshot.clone()
        };
        let next = Request {
            press: key(MidiNote::new(72)?, next_snapshot.revision()),
            snapshot: next_snapshot,
        };
        let (sender, incoming) = mpsc::channel();
        let controls = &press.controls;
        let original = snapshot.revision();
        let (next, tail) = std::thread::scope(|scope| {
            scope.spawn(move || {
                // Wait for each rendered block so coalescing cannot hide the preview.
                for phase in std::iter::once(live_edit::Phase::Preview).chain(end) {
                    let hz = match phase {
                        live_edit::Phase::Preview => 700.,
                        live_edit::Phase::Restored => 1200.,
                        live_edit::Phase::Committed => 900.,
                    };
                    let publication = controls
                        .publish(live_edit::Edit {
                            target:
                                perty_render::owned_patch::jobs::LiveParameterTarget::node_field(
                                    node, "/cutoff",
                                ),
                            phase,
                            value: perty_render::owned_patch::jobs::ParameterValue::new(hz)
                                .unwrap(),
                            revision: if phase == live_edit::Phase::Committed {
                                next.press.revision
                            } else {
                                original
                            },
                        })
                        .unwrap();
                    let deadline = Instant::now() + Duration::from_secs(3);
                    while controls
                        .take_receipt()
                        .unwrap()
                        .is_none_or(|r| r.id != publication.id)
                    {
                        assert!(Instant::now() < deadline);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                assert!(sender.send(next).is_ok());
            });
            render(
                &press,
                plan,
                None,
                &incoming,
                &reports.sender(),
                |_, _| None,
                true,
            )
        })?
        .ok_or("missing tail")?;
        assert_eq!(tail.can_reuse(&next.press), end.is_some());
        tail.plan.interrupt()?;
    }
    Ok(())
}

#[test]
fn released_during_preload_reports_rendered_signal() -> Result<(), Box<dyn std::error::Error>> {
    let _guard = DEVICE_TEST.lock().unwrap();
    let mut ui = crate::test_runtime();
    let signal = Rc::new(Cell::new(None));
    let received = signal.clone();
    let reports = ui.mailbox(Capacity::new(8)?, move |_, report: Report| {
        if let Event::Released(seen) = report.event {
            received.set(Some(seen));
        }
        Ok(())
    })?;
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let gate = Arc::new(Gate::default());
    let press = Arc::new(Press {
        missing_at_press: gate.missing(),
        keys: Default::default(),
        output: Some(gate.clone()),
        source: Source::Key(
            perty_project::identity::InstrumentId::try_from(23)?,
            MidiNote::new(69)?,
            None,
        ),
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(true),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    let mut plan = Audition::prepare(
        &snapshot,
        press.source.patch().ok_or("key")?.0,
        press.source.patch().ok_or("key")?.1,
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::On,
    )?;
    plan.press()?;
    // A disconnected request channel ends the loop on the first settled block.
    let mut device = Device::preloading(gate)?;
    let mut pcm = [0.; super::super::device::BLOCK * 2];
    // Leave 16 held-note frames in the renderer carry so the release block inside
    // `render()` observes audible signal before the zero-release envelope settles.
    let pre_samples = (super::super::device::BLOCK - 16) * 2;
    plan.render(&mut pcm[..pre_samples])?;
    device.publish(&pcm)?;
    assert!(!device.playing());
    let (sender, incoming) = mpsc::channel();
    drop(sender);
    render(
        &press,
        plan,
        Some(device),
        &incoming,
        &reports.sender(),
        |_, _| None,
        true,
    )?;
    Driver::new(&mut ui).settle()?;
    assert_eq!(signal.get(), Some(true));
    Ok(())
}

#[test]
fn chord_keys_join_a_held_key_and_leave_with_it() -> Result<(), Box<dyn std::error::Error>> {
    use perty_project::{notes::NoteVelocity, sampling::UnitValue};
    let mut ui = crate::test_runtime();
    let refused = Rc::new(std::cell::RefCell::new(Vec::new()));
    let received = refused.clone();
    let reports = ui.mailbox(Capacity::new(8)?, move |_, report: Report| {
        if let Event::KeyRefused(reason) = report.event {
            received.borrow_mut().push(reason);
        }
        Ok(())
    })?;
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable).map_err(crate::document::app_error)?;
    let snapshot = song.core.snapshot();
    let instrument = perty_project::identity::InstrumentId::try_from(23)?;
    let note = |key| MidiNote::new(key);
    let press = Arc::new(Press {
        missing_at_press: perty_engine::time::FrameCount::ZERO,
        output: None,
        source: Source::Key(instrument, note(60)?, None),
        keys: Default::default(),
        revision: snapshot.revision(),
        controls: live_edit::Lane::default(),
        latch: false,
        release: AtomicBool::new(true),
        stop: AtomicBool::new(false),
        load: Default::default(),
    });
    let velocity = Some(NoteVelocity::new(UnitValue::MAX));
    // One more key than a chord can hold, and one that has already left.
    for key in 61..=76 {
        let key = note(key)?;
        press.keys.push(|| sequence::Input {
            midi: None,
            key,
            velocity,
            at: None,
        });
    }
    let key = note(61)?;
    press.keys.push(|| sequence::Input {
        midi: None,
        key,
        velocity: None,
        at: None,
    });
    let mut plan = Audition::prepare(
        &snapshot,
        instrument,
        note(60)?,
        DeviceSampleRate::DVD_QUALITY,
        LiveControls::On,
    )?;
    plan.press()?;
    let (sender, incoming) = mpsc::channel();
    drop(sender);
    // The loop only ends when every key has been released.
    render(
        &press,
        plan,
        None,
        &incoming,
        &reports.sender(),
        |_, _| None,
        true,
    )?;
    Driver::new(&mut ui).settle()?;
    let refused = refused.borrow();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].starts_with("E5 is silent"), "{refused:?}");
    Ok(())
}

#[test]
fn a_held_key_takes_a_cable_edit_or_plays_on_without_it() -> Result<(), Box<dyn std::error::Error>>
{
    use perty_project::authoring::operations::{GraphEdit, ProjectOperation};
    let mut song = crate::song::Song::connection_lab().map_err(crate::document::app_error)?;
    let apart = song.core.snapshot();
    let cable = song.case.take().ok_or("cable")?.cable;
    song.connect(cable.clone())
        .map_err(crate::document::app_error)?;
    let joined = song.core.snapshot();
    let edges = &joined.document().data().instruments[0].patch.graph.edges;
    let past = edges.iter().find(|edge| edge.from.node == cable.to.node);
    let mut around = cable;
    around.to = past.ok_or("filter output")?.to.clone();
    song.apply(ProjectOperation::Graph(GraphEdit::Connect(around)))
        .map_err(crate::document::app_error)?;
    let around = song.core.snapshot();

    let instrument = perty_project::identity::InstrumentId::try_from(23)?;
    let (key, rate) = (MidiNote::new(60)?, DeviceSampleRate::DVD_QUALITY);
    for (edit, expected, programs) in [
        (around, &["prepared", "prepared", "taken"][..], 2),
        (apart, &["prepared", "refused"][..], 1),
    ] {
        let mut ui = crate::test_runtime();
        let heard = Rc::new(std::cell::RefCell::new(Vec::new()));
        let received = heard.clone();
        let reports = ui.mailbox(Capacity::new(16)?, move |_, report: Report| {
            received.borrow_mut().push(match report.event {
                Event::Prepared(..) => "prepared",
                Event::SettingsTaken(_) => "taken",
                Event::SettingsRefused(_) => "refused",
                _ => return Ok(()),
            });
            Ok(())
        })?;
        let press = Arc::new(Press {
            missing_at_press: perty_engine::time::FrameCount::ZERO,
            output: None,
            source: Source::Key(instrument, key, None),
            keys: Default::default(),
            revision: joined.revision(),
            controls: live_edit::Lane::default(),
            latch: false,
            release: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            load: Default::default(),
        });
        let mut plan = Audition::prepare(&joined, instrument, key, rate, LiveControls::On)?;
        plan.press()?;
        press.controls.change_settings(edit)?;
        let (sender, incoming) = mpsc::channel();
        drop(sender);
        let observed = std::cell::Cell::new(0);
        let observe = |_: &mut Audition, _| {
            observed.set(observed.get() + 1);
            None
        };
        let sender = reports.sender();
        render(&press, plan, None, &incoming, &sender, observe, true)?;
        Driver::new(&mut ui).settle()?;
        assert_eq!(*heard.borrow(), expected);
        assert_eq!(observed.get(), programs);
    }
    Ok(())
}
