//! Compiles edited arrangements beside the audio producer.
use super::*;

/// What makes the running arrangement play an edited project.
pub(super) enum Compiled {
    /// The plan that plays goes on with other values.
    Settings(Box<PreparedSettings>),
    Plan(Box<PreparedArrangementProgram>),
}

pub(super) struct CompiledCandidate {
    pub(super) observation: Option<Box<AnalysisPlan>>,
    pub(super) snapshot: ProjectSnapshot,
    pub(super) outcome: Result<Compiled, String>,
}

/// Ensures the scoped background compiler thread exits even if the producer unwinds.
pub(super) struct CompilerShutdown<'a> {
    pub(super) stop: &'a AtomicBool,
    pub(super) updates: &'a ArrangementUpdates,
}

impl Drop for CompilerShutdown<'_> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.updates.wake();
    }
}

/// Compiles each update and leaves the newest result in `ready` until `stopped`.
/// An edit that only changes settings of what is `playing` needs no plan.
/// A failing queue ends only this thread. Playback keeps its running plan.
pub(super) fn compile_updates(
    updates: &ArrangementUpdates,
    ready: &Mutex<Option<CompiledCandidate>>,
    playing: &Mutex<SettingsBase>,
    rate: DeviceSampleRate,
    observing: bool,
    stopped: impl Fn() -> bool,
) {
    while !stopped() {
        let snapshot = match updates.take_or_wait(&stopped) {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) | Err(_) => break,
        };
        let ordinal = snapshot.revision().ordinal().as_u64();
        let Ok(base) = playing.lock().map(|base| base.clone()) else {
            break;
        };
        // A project that cannot be compiled says why as a plan.
        let outcome = match base.prepare(&snapshot) {
            Ok(settings) => Ok(Compiled::Settings(Box::new(settings))),
            Err(_) => PreparedArrangementProgram::compile(&snapshot, rate)
                .map(Compiled::Plan)
                .map_err(|error| error.to_string()),
        };
        // Skip publishing a superseded compile result if a newer edit already arrived.
        if ordinal < updates.latest_ordinal() {
            drop(outcome);
            continue;
        }
        let observation = match &outcome {
            Ok(Compiled::Plan(program)) if observing => Some(AnalysisPlan::prepare(program)),
            _ => None,
        };
        // Swap under the lock and drop any displaced candidate outside the critical section.
        let displaced = match ready.lock() {
            Ok(mut slot) => slot.replace(CompiledCandidate {
                snapshot,
                outcome,
                observation,
            }),
            Err(_) => break,
        };
        drop(displaced);
    }
}
