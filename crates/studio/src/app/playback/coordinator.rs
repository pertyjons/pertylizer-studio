//! Application output ownership. UI admissions are serialized before worker dispatch.
use super::{
    Controller, device,
    output::{Gate, Generation},
};
use crate::console::{Console, Level, Source};
use pert_ui::{Capacity, Mailbox, prelude::*};
use std::{cell::RefCell, rc::Rc, sync::Arc};

type Continuation = Box<dyn FnOnce(&mut Runtime) -> Result<(), RuntimeError>>;
type ResultMessage = Result<String, String>;

struct Probe {
    gate: Arc<Gate>,
    _completion: Mailbox<ResultMessage>,
    after: Option<Continuation>,
}

pub(crate) struct Coordinator {
    pub(super) enabled: Signal<bool>,
    probe: RefCell<Option<Probe>>,
    pub(in crate::app) message: Signal<String>,
    console: Console,
}

impl Coordinator {
    pub(in crate::app) fn new(ui: &Runtime, console: Console) -> Rc<Self> {
        Rc::new(Self {
            enabled: ui.signal(cfg!(all(target_os = "linux", not(test)))),
            probe: RefCell::default(),
            message: ui.signal(String::new()),
            console,
        })
    }

    pub(super) fn busy(&self) -> bool {
        self.probe.borrow().is_some()
    }

    pub(in crate::app) fn cancel(&self) {
        if let Some(probe) = self.probe.borrow().as_ref() {
            probe.gate.cancel();
        }
    }

    pub(in crate::app) fn after_stop(
        &self,
        ui: &mut Runtime,
        action: impl FnOnce(&mut Runtime) -> Result<(), RuntimeError> + 'static,
    ) -> Result<(), RuntimeError> {
        if !self.busy() {
            return action(ui);
        }
        let mut slot = self.probe.borrow_mut();
        if let Some(probe) = slot.as_mut() {
            probe.gate.cancel();
            if probe.after.is_none() {
                probe.after = Some(Box::new(action));
                return Ok(());
            }
        }
        drop(slot);
        self.report(
            Level::Warning,
            "Another action is waiting for audio shutdown. Try again after it completes.".into(),
        )
    }

    pub(crate) fn defer_quit(&self) -> bool {
        let mut slot = self.probe.borrow_mut();
        let Some(probe) = slot.as_mut() else {
            return false;
        };
        probe.gate.cancel();
        // Confirmed quit supersedes a queued replacement. The primary close
        // handler checks the current project's save state again after retirement.
        probe.after = Some(Box::new(|ui| {
            let _receipt = ui.request_close(&ui.primary_window())?;
            Ok(())
        }));
        true
    }

    fn report(&self, level: Level, text: String) -> Result<(), RuntimeError> {
        self.console.record(Source::Audio, level, &text);
        self.message.set(text)
    }

    fn complete(
        &self,
        ui: &mut Runtime,
        gate: &Arc<Gate>,
        result: ResultMessage,
    ) -> Result<(), RuntimeError> {
        let Some(probe) = self
            .probe
            .borrow_mut()
            .take_if(|p| Arc::ptr_eq(&p.gate, gate))
        else {
            return Ok(());
        };
        let (level, text) = match result {
            _ if gate.cancelled() && !gate.failed() => (Level::Info, "Audio test stopped".into()),
            Ok(text) => (Level::Info, text),
            Err(error) => (Level::Error, error),
        };
        self.report(level, text)?;
        if let Some(next) = probe.after {
            next(ui)?;
        }
        Ok(())
    }
}

impl Controller {
    pub(in crate::app) fn test_output(&self, ui: &Runtime) -> Result<(), RuntimeError> {
        let owner = &self.coordinator;
        let refusal = if !owner.enabled.get()? {
            Some("Enable audio output before testing")
        } else if let Some(reason) = device::shutdown_warning() {
            Some(reason)
        } else if self.state.current.borrow().is_some()
            || self.state.recording.get()?.is_some()
            || self.state.cancelled.borrow().is_some()
            || owner.busy()
            || !device::available()
        {
            Some("Stop playback and wait for the output to close before testing")
        } else {
            None
        };
        if let Some(reason) = refusal {
            return owner.report(Level::Warning, reason.into());
        }
        // Pointer identity cannot be recycled while any completion still holds the gate.
        let gate = Arc::new(Gate::default());
        let target = Rc::downgrade(owner);
        let token = gate.clone();
        let completion = ui.mailbox(Capacity::new(1)?, move |ui, result| {
            if let Some(owner) = target.upgrade() {
                owner.complete(ui, &token, result)?;
            }
            Ok(())
        })?;
        let sender = completion.sender();
        let worker = gate.clone();
        owner.message.set("Testing output…".into())?;
        let spawned = std::thread::Builder::new()
            .name("studio-test-output".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(|| probe(worker.clone(), true))
                    .map_err(|_| {
                        worker
                            .record_failure(|| "Audio test worker failed".to_owned())
                            .to_owned()
                    })
                    .and_then(|r| r.map_err(|e| e.to_string()));
                // Exactly one result per dedicated mailbox. Closed means Studio has gone away.
                if let Err(pert_ui::SendError::Full(_)) = sender.send(result) {
                    eprintln!("Duplicate audio test completion");
                }
            });
        if let Err(error) = spawned {
            return owner.report(Level::Error, error.to_string());
        }
        owner.probe.replace(Some(Probe {
            gate,
            _completion: completion,
            after: None,
        }));
        Ok(())
    }
}

fn probe(gate: Arc<Gate>, audible: bool) -> ResultMessageJob {
    use perty_project::authoring::jobs::JobError;
    let mut device = device::Device::open(gate.clone(), Generation::FIRST)?;
    let rate = device.rate;
    let tone_frames = u64::from(rate.as_u32()) / 2;
    let mut position = 0;
    while !gate.cancelled() {
        let mut block = [0.; device::BLOCK * 2];
        for pair in block.as_chunks_mut::<2>().0 {
            if audible && position < tone_frames {
                let t = position as f64 / rate.as_f64();
                let fade = (t.min(0.5 - t) * 100.).min(1.);
                let value = (0.1 * fade * (std::f64::consts::TAU * 440. * t).sin()) as f32;
                *pair = [value; 2];
            }
            position += 1;
        }
        device.publish(&block)?;
        if gate.consumed().as_u64() >= tone_frames + device.drain_margin().as_u64() {
            break;
        }
    }
    let report = device.description();
    device.finish()?;
    if gate.cancelled() {
        return Err(JobError::State);
    }
    Ok(report)
}
type ResultMessageJob = Result<String, perty_project::authoring::jobs::JobError>;

#[cfg(test)]
mod tests;
