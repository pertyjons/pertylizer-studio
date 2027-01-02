//! Stream a live arrangement on the document's existing preview worker with
//! background compilation, live quantum-rate parameter updates, seamless
//! one-quantum crossfade replacement, and last-valid-plan retention.
//!
//! [`play`] owns the plan, the device and the compiler thread. [`Stream`] is the
//! loop between them: it takes in changes, renders a block, hands it to the
//! device and reports to the UI.
mod clock;
mod compiler;
mod edits;
mod notifications;
mod replacement;
mod stream;
mod underrun;
use super::super::{
    ActiveUnderrun, ArrangementUpdates, RenderBudgetTenths, UnderrunReport, device::BLOCK,
    updates::SeekGeneration,
};
use super::{Device, Event, Press, Report, Source, live_edit, send};
use crate::app::analyze::{Clock as AnalysisClock, Replacement as AnalysisPlan};
use clock::Clock;
use compiler::{Compiled, CompiledCandidate, CompilerShutdown, compile_updates};
use edits::Edits;
use notifications::PendingNotifications;
use pert_ui::{SendError, UiSender};
use perty_core::units::DeviceSampleRate;
use perty_engine::{host::live::UpdateVersion, time::FrameCount};
use perty_project::{
    authoring::revision::ProjectSnapshot, automation::SongTick, transport::TransportLoop,
};
use perty_render::owned_patch::jobs::JobError;
use perty_render::owned_patch::jobs::{
    ArrangementPlayback, LiveParameterTarget, ParameterValue, PreparedArrangementProgram,
    PreparedSettings, ReplaceCompiledAttempt, ReplacementStatus, SettingsAttempt, SettingsBase,
};
use replacement::{Offer, Replacement};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex, TryLockError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use stream::Stream;
use underrun::UnderrunMonitor;

const MAX_REFUSED_RETRIES: u8 = 3;
const UNDERRUN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

pub(super) fn play(
    press: &Arc<Press>,
    snapshot: &ProjectSnapshot,
    mut device: Option<Device>,
    rate: DeviceSampleRate,
    ui: &UiSender<Report>,
    analysis: &crate::app::analyze::Input,
) -> Result<(), JobError> {
    let Source::Arrangement {
        repeat,
        seek,
        region,
        updates,
    } = &press.source
    else {
        return Err(JobError::State);
    };
    let stopped = || press.stopped() || ui.is_closed();
    if stopped() {
        return Ok(());
    }
    let around = *region.lock().map_err(|_| JobError::Poisoned)?;
    let mut playback = ArrangementPlayback::prepare_looped(snapshot, rate, around)?;
    let observation = analysis.transport(&mut playback, rate, "Arrangement");
    playback.enable_meters()?;
    let observing = observation.is_some();
    let period = Duration::from_secs_f64(
        f64::from(u32::try_from(BLOCK).map_err(|_| JobError::State)?) / rate.as_f64(),
    );

    let stop_compiler = AtomicBool::new(false);
    let ready: Mutex<Option<CompiledCandidate>> = Mutex::new(None);
    let playing = Mutex::new(playback.settings_base().clone());

    let result = std::thread::scope(|scope| -> Result<(), JobError> {
        let _compiler = scope.spawn(|| {
            compile_updates(updates, &ready, &playing, rate, observing, || {
                stop_compiler.load(Ordering::Acquire) || stopped()
            });
        });
        // The guard must drop inside the scope, which joins the compiler as it ends.
        let _shutdown = CompilerShutdown {
            stop: &stop_compiler,
            updates,
        };

        if stopped()
            || !send(
                ui,
                Report {
                    press: press.clone(),
                    event: Event::ArrangementPrepared(
                        rate,
                        playback.live_targets().cloned().collect(),
                        playback.parameter_warning().map(str::to_owned),
                    ),
                },
            )
        {
            return Ok(());
        }
        let now = Instant::now();
        Stream {
            observation,
            next_meter: now,
            generation: SeekGeneration::default(),
            seeking: None,
            press,
            ui,
            repeat,
            seek,
            region,
            around,
            updates,
            ready: &ready,
            playing: &playing,
            playback: &mut playback,
            device: &mut device,
            notifications: PendingNotifications::default(),
            replacement: Replacement::new(snapshot),
            edits: Edits::new(snapshot),
            clock: Clock::new(now, period),
            underruns: UnderrunMonitor::new(now, period),
            period,
        }
        .run()
    });

    drop(device);
    if result.is_ok() && !stopped() {
        playback.stop()?;
    } else if let Err(error) = playback.stop() {
        eprintln!("Arrangement playback retirement failed: {error}");
    }
    result
}

#[cfg(test)]
mod tests;
