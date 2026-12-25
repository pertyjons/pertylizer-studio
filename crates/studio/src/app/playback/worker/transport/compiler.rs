//! Compiles edited arrangements beside the audio producer.
use super::*;

pub(super) struct CompiledCandidate {
    pub(super) observation: Option<Box<AnalysisPlan>>,
    pub(super) snapshot: ProjectSnapshot,
    pub(super) outcome: Result<Box<PreparedArrangementProgram>, String>,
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
/// A failing queue ends only this thread. Playback keeps its running plan.
pub(super) fn compile_updates(
    updates: &ArrangementUpdates,
    ready: &Mutex<Option<CompiledCandidate>>,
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
        let outcome =
            PreparedArrangementProgram::compile(&snapshot, rate).map_err(|error| error.to_string());
        // Skip publishing a superseded compile result if a newer edit already arrived.
        if ordinal < updates.latest_ordinal() {
            drop(outcome);
            continue;
        }
        let observation = outcome
            .as_ref()
            .ok()
            .filter(|_| observing)
            .map(|p| AnalysisPlan::prepare(p));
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
