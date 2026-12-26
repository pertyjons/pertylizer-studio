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
fn silent_settings_probe_retires_output() -> Result<(), perty_project::authoring::jobs::JobError> {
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
    let completion = ui.mailbox(Capacity::new(1)?, move |ui, result| {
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
    }));
    owner.after_stop(&mut ui, |_| panic!("superseded"))?;
    assert!(owner.defer_quit());
    assert!(sender.send(Ok(String::new())).is_ok());
    ui.flush(std::time::Duration::ZERO)?;
    let requests = ui.take_presentation_requests()?;
    assert_eq!(requests.len(), 1);
    assert!(
        matches!(requests[0].action(),pert_ui::PresentationAction::Close(id) if *id==ui.primary_window())
    );
    assert!(!owner.busy());
    Ok(())
}
