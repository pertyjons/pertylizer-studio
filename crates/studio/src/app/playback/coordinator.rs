//! Application output ownership. UI admissions are serialized before worker dispatch.
use super::{
    Controller, calibration, device,
    output::{Gate, Generation},
};
use crate::console::{Console, Level, Source};
use pert_ui::{Capacity, Mailbox, prelude::*};
use std::{cell::RefCell, rc::Rc, sync::Arc};

use super::settings::{Endpoint, Output, Storage};
pub(in crate::app) type Continuation = Box<dyn FnOnce(&mut Runtime) -> Result<(), RuntimeError>>;
type ResultMessage = Result<String, String>;

pub(in crate::app) enum Operation {
    Discover,
    Test,
    Validate(Continuation),
    Calibrate(Signal<Option<calibration::Report>>),
}

enum Update {
    Outputs(Vec<Output>),
    Measurements(calibration::Report),
}

struct Probe {
    gate: Arc<Gate>,
    _completion: Mailbox<(ResultMessage, Option<Update>)>,
    after: Option<Continuation>,
    success: Option<Continuation>,
}

pub(crate) struct Coordinator {
    #[cfg(target_os = "linux")]
    pub(super) midi: super::midi::Destination,
    pub(in crate::app) storage: RefCell<Storage>,
    pub(in crate::app) working: Signal<bool>,
    /// The work only reads what the devices offer.
    pub(in crate::app) scanning: Signal<bool>,
    pub(in crate::app) choices: Signal<Option<Vec<Output>>>,
    pub(in crate::app) enabled: Signal<bool>,
    probe: RefCell<Option<Probe>>,
    pub(in crate::app) message: Signal<String>,
    console: Console,
}

impl Coordinator {
    pub(in crate::app) fn new(ui: &Runtime, console: Console) -> Rc<Self> {
        Rc::new(Self {
            #[cfg(target_os = "linux")]
            midi: Default::default(),
            storage: RefCell::new(Storage::load(None).0),
            working: ui.signal(false),
            scanning: ui.signal(false),
            choices: ui.signal(None),
            enabled: ui.signal(cfg!(all(target_os = "linux", not(test)))),
            probe: RefCell::default(),
            message: ui.signal(String::new()),
            console,
        })
    }

    pub(super) fn busy(&self) -> bool {
        self.probe.borrow().is_some()
    }

    /// A test or a check of the output runs, which a change of tab would hide.
    pub(in crate::app) fn testing(&self) -> Result<bool, RuntimeError> {
        Ok(self.working.get()? && !self.scanning.get()?)
    }

    pub(in crate::app) fn calibration_status(&self) -> Option<(String, bool)> {
        let slot = self.probe.borrow();
        let gate = &slot.as_ref()?.gate;
        if gate.cancelled() {
            return Some(("Stopping test…".into(), true));
        }
        let text = gate.details.try_lock().ok()?;
        (!text.is_empty()).then(|| (text.clone(), false))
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
        self.working.set(false)?;
        self.scanning.set(false)?;
        let success = result.is_ok() && !gate.cancelled() && !gate.failed();
        let (level, text) = match result {
            _ if gate.cancelled() && !gate.failed() => (Level::Info, "Audio test stopped".into()),
            Ok(text) if text.starts_with("Partial scan") => (Level::Warning, text),
            Ok(text) => (Level::Info, text),
            Err(error) => (Level::Error, error),
        };
        self.report(level, text)?;
        if success && let Some(commit) = probe.success {
            commit(ui)?;
        }
        if let Some(next) = probe.after {
            next(ui)?;
        }
        Ok(())
    }
}

impl Controller {
    pub(in crate::app) fn output_busy(&self) -> Result<bool, RuntimeError> {
        Ok(self.state.current.borrow().is_some()
            || self.state.recording.get()?.is_some()
            || self.state.cancelled.borrow().is_some()
            || self.coordinator.busy()
            || !device::available())
    }
    pub(in crate::app) fn output_status(&self) -> String {
        if let Some(reason) = device::shutdown_warning() {
            return reason.to_owned();
        }
        let current = self.state.current.borrow();
        let Some(gate) = current.as_ref().and_then(|press| press.output.as_ref()) else {
            return "No active playback output".into();
        };
        if let Some(reason) = gate.reason() {
            return reason.to_owned();
        }
        let Ok(info) = gate.details.try_lock() else {
            return "Opening…".into();
        };
        if info.is_empty() {
            return "Opening…".into();
        }
        format!(
            "{info} · callback {} · {} missing",
            gate.observed().as_u64(),
            gate.missing().as_u64()
        )
    }
    pub(in crate::app) fn test_output(
        &self,
        ui: &Runtime,
        request: Output,
        operation: Operation,
    ) -> Result<(), RuntimeError> {
        let owner = &self.coordinator;
        let refusal = if !owner.enabled.get()? {
            Some("Enable audio output before testing")
        } else if let Some(reason) = device::shutdown_warning() {
            Some(reason)
        } else if self.output_busy()? {
            Some("Stop playback and wait for the output to close before testing")
        } else {
            None
        };
        if let Some(reason) = refusal {
            return owner.report(Level::Warning, reason.into());
        }
        // Pointer identity cannot be recycled while any completion still holds the gate.
        let scan = matches!(operation, Operation::Discover);
        let audible = matches!(operation, Operation::Test);
        let (success, measurements) = match operation {
            Operation::Validate(commit) => (Some(commit), None),
            Operation::Calibrate(report) => {
                report.set(None)?;
                (None, Some(report))
            }
            _ => (None, None),
        };
        let calibrate = measurements.is_some();
        let gate = Arc::new(Gate::requested(request));
        let target = Rc::downgrade(owner);
        let token = gate.clone();
        let completion = ui.mailbox(
            Capacity::new(1)?,
            move |ui, (result, choices): (ResultMessage, Option<Update>)| {
                if let Some(owner) = target.upgrade() {
                    if !token.cancelled()
                        && let Some(update) = choices
                        && owner
                            .probe
                            .borrow()
                            .as_ref()
                            .is_some_and(|p| Arc::ptr_eq(&p.gate, &token))
                    {
                        match update {
                            Update::Outputs(list) => owner.choices.set(Some(list))?,
                            Update::Measurements(report) if result.is_ok() && !token.failed() => {
                                if let Some(target) = &measurements {
                                    target.set(Some(report))?;
                                }
                            }
                            Update::Measurements(_) => {}
                        }
                    }
                    owner.complete(ui, &token, result)?;
                }
                Ok(())
            },
        )?;
        let sender = completion.sender();
        let worker = gate.clone();
        owner.message.set(
            if calibrate {
                "Measuring synth performance silently… Usually 12–16 seconds."
            } else if scan {
                "Checking outputs…"
            } else if audible {
                "Testing output…"
            } else {
                "Validating output…"
            }
            .into(),
        )?;
        let spawned = std::thread::Builder::new()
            .name("studio-test-output".into())
            .spawn(move || {
                let mut choices = None;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if calibrate {
                        let report = calibration::run(&worker)?;
                        let message =
                            "Performance test complete. See measurements in Audio.".to_owned();
                        choices = Some(Update::Measurements(report));
                        return Ok(message);
                    }
                    if !scan {
                        return probe(worker.clone(), audible);
                    }
                    let mut list = Vec::new();
                    let mut errors = Vec::new();
                    for endpoint in [Endpoint::System, Endpoint::PipeWire] {
                        if worker.cancelled() {
                            break;
                        }
                        match device::discover(endpoint) {
                            Ok(items) => list.extend(items),
                            Err(e) => errors.push(format!("{}: {e}", endpoint.label())),
                        }
                    }
                    let empty = list.is_empty();
                    choices = Some(Update::Outputs(list));
                    if empty {
                        return Err(device::error(format!(
                            "No supported outputs. {}",
                            errors.join(" · ")
                        )));
                    }
                    if errors.is_empty() {
                        Ok("Outputs refreshed.".into())
                    } else {
                        Ok(format!("Partial scan: {}", errors.join(" · ")))
                    }
                }))
                .map_err(|_| {
                    worker
                        .record_failure(|| "Audio test worker failed".to_owned())
                        .to_owned()
                })
                .and_then(|r| r.map_err(|e| e.to_string()));
                // Exactly one result per dedicated mailbox. Closed means Studio has gone away.
                if let Err(pert_ui::SendError::Full(_)) = sender.send((result, choices)) {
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
            success,
        }));
        owner.scanning.set(scan)?;
        owner.working.set(true)
    }
}

fn tone(t: f64) -> f32 {
    let fade = (t.min(0.5 - t) * 100.).clamp(0., 1.);
    (0.1 * fade * (std::f64::consts::TAU * 440. * t).sin()) as f32
}
fn probe(gate: Arc<Gate>, audible: bool) -> ResultMessageJob {
    use perty_render::owned_patch::jobs::JobError;
    let mut device = device::Device::open(gate.clone(), Generation::FIRST)?;
    let rate = device.rate;
    let tone_frames = u64::from(rate.as_u32()) / 2;
    let mut position = 0;
    while !gate.cancelled() {
        let mut block = [0.; device::BLOCK * 2];
        for pair in block.as_chunks_mut::<2>().0 {
            if audible && position < tone_frames {
                let t = position as f64 / rate.as_f64();
                let value = tone(t);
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
type ResultMessageJob = Result<String, perty_render::owned_patch::jobs::JobError>;

#[cfg(test)]
mod tests;
