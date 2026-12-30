use super::*;
use std::cell::Cell;

#[test]
fn replacement_waits_for_the_matching_probe_and_rejects_late_reports() -> Result<(), RuntimeError> {
    let mut ui = crate::test_runtime();
    let owner = Coordinator::new(&ui, Console::new(&ui));
    let gate = Arc::new(Gate::default());
    let other = Arc::new(Gate::default());
    owner.probe.replace(Some(Probe {
        gate: gate.clone(),
        _completion: ui.mailbox(Capacity::new(1)?, |_, _| Ok(()))?,
        after: None,
        success: None,
    }));
    let resumed = Rc::new(Cell::new(false));
    let done = resumed.clone();
    owner.after_stop(&mut ui, move |_| {
        done.set(true);
        Ok(())
    })?;
    assert!(gate.cancelled());
    owner.complete(&mut ui, &other, Ok("stale".into()))?;
    assert!(owner.busy());
    assert!(!resumed.get());
    owner.complete(&mut ui, &gate, Ok("late success".into()))?;
    assert!(!owner.busy());
    assert!(resumed.get());
    assert_eq!(owner.message.get()?, "Audio test stopped");
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "uses the default output with silent samples"]
fn silent_settings_probe_retires_output() -> Result<(), perty_render::owned_patch::jobs::JobError> {
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let gate = Arc::new(Gate::default());
    let status = probe(gate.clone(), false)?;
    assert!(status.contains("Hz"));
    assert!(gate.observed().as_u64() > 0);
    assert!(device::available());
    Ok(())
}

#[test]
fn quit_supersedes_a_document_replacement_after_mailbox_delivery() -> Result<(), RuntimeError> {
    use pert_ui::host::HostIntegration;
    let mut ui = crate::test_runtime();
    let owner = Coordinator::new(&ui, Console::new(&ui));
    let gate = Arc::new(Gate::default());
    let token = gate.clone();
    let target = Rc::downgrade(&owner);
    let completion = ui.mailbox(Capacity::new(1)?, move |ui, (result, _)| {
        target
            .upgrade()
            .ok_or(RuntimeError::Unmounted)?
            .complete(ui, &token, result)
    })?;
    let sender = completion.sender();
    owner.probe.replace(Some(Probe {
        gate,
        _completion: completion,
        after: None,
        success: None,
    }));
    owner.after_stop(&mut ui, |_| panic!("superseded"))?;
    assert!(owner.defer_quit());
    assert!(sender.send((Ok(String::new()), None)).is_ok());
    ui.flush(std::time::Duration::ZERO)?;
    let requests = ui.take_presentation_requests()?;
    assert_eq!(requests.len(), 1);
    assert!(
        matches!(requests[0].action(),pert_ui::PresentationAction::Close(id) if *id==ui.primary_window())
    );
    assert!(!owner.busy());
    Ok(())
}

#[test]
fn test_tone_fades_and_uses_the_playback_gain() {
    use super::super::output::Frame;
    let gate = Gate::default();
    gate.start(Generation::FIRST);
    let mut samples = [0.; 48000];
    let mut position = 0;
    gate.fill(&mut samples, || {
        let sample = tone(f64::from(position) / 48000.);
        position += 1;
        Some(Frame {
            generation: Generation::FIRST,
            stereo: [sample; 2],
        })
    });
    let peak = samples.iter().map(|n| n.abs()).fold(0., f32::max);
    assert!((peak - 0.0125).abs() < 0.000001);
    assert_eq!(samples[0], 0.);
    assert!(samples[47999].abs() < 0.00001);
    assert!(
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .all(|pair| pair[0] == pair[1])
    );
    assert_eq!(tone(0.5), 0.);
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "uses the local PipeWire sink with silent samples"]
fn silent_settings_probe_reopens_saved_pipewire() -> Result<(), Box<dyn std::error::Error>> {
    use super::super::settings::{Period, Rate};
    let _guard = super::super::DEVICE_TEST.lock().unwrap();
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("audio.json");
    let requested = Output {
        endpoint: Endpoint::PipeWire,
        rate: Rate::Hz48000,
        period: Period::Frames256,
    };
    assert!(device::discover(Endpoint::PipeWire)?.contains(&requested));
    let status = probe(Arc::new(Gate::requested(requested)), false)?;
    eprintln!("{status}");
    let (mut storage, _) = Storage::load(Some(file.clone()));
    storage.save(requested, false)?;
    let saved = Storage::load(Some(file))
        .0
        .applied
        .ok_or("missing output")?;
    assert_eq!(saved, requested);
    let status = probe(Arc::new(Gate::requested(saved)), false)?;
    assert!(status.contains("alsa:pipewire"));
    assert!(device::available());
    Ok(())
}
