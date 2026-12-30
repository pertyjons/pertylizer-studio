//! Run the same bundled arrangement through each candidate. The renderer
//! does real work, but only silence ever reaches the playback queue.
use super::{
    Load,
    device::{self, BLOCK, BLOCK_FRAMES, Device},
    load::LoadReading,
    output::{Gate, Generation},
    settings::{Output, Period, Rate},
};
use perty_engine::time::FrameCount;
use perty_project::{
    archive::DecodedArchive,
    authoring::revision::{OpenInstanceCount, OpenInstanceRegistry, ProjectSnapshot},
};
use perty_render::owned_patch::jobs::ArrangementPlayback;
use perty_render::owned_patch::jobs::JobError;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct Report {
    pub(in crate::app) recommendation: Option<Output>,
    pub(in crate::app) details: String,
}

impl Report {
    pub(in crate::app) fn summary(&self) -> String {
        self.recommendation.map_or_else(
            || "No stable combination found.".into(),
            |output| format!("Recommended: {}", output.label()),
        )
    }
}

fn example() -> Result<ProjectSnapshot, JobError> {
    // No Studio document, file session, history or recovery allocation.
    let DecodedArchive::Native {
        document, assets, ..
    } = crate::song::Song::example_archive().map_err(device::error)?
    else {
        return Err(device::error("Unsupported calibration example"));
    };
    Ok(OpenInstanceRegistry::new(OpenInstanceCount::new(1))
        .open(document.into_candidate(), assets)
        .map_err(device::error)?
        .snapshot())
}

fn candidates(request: Output, available: &[Output]) -> Vec<Output> {
    // Shorter periods first. Prefer 48 kHz at equal frame counts.
    let mut list = Vec::new();
    for period in [Period::Frames128, Period::Frames256, Period::Frames512] {
        for rate in [Rate::Hz48000, Rate::Hz44100] {
            let trial = Output {
                rate,
                period,
                ..request
            };
            if available.contains(&trial) {
                list.push(trial);
            }
        }
    }
    list
}

fn stable(load: &LoadReading) -> bool {
    load.missing == FrameCount::ZERO && load.late == 0 && load.most.is_some_and(|p| p <= 70)
}

fn measure(
    parent: &Gate,
    request: Output,
    snapshot: &ProjectSnapshot,
) -> Result<LoadReading, JobError> {
    let rate = request.rate.value().ok_or(JobError::State)?;
    let mut plan = ArrangementPlayback::prepare(snapshot, rate)?;
    if parent.cancelled() {
        return Err(JobError::State);
    }
    // Each attempt owns a fresh lease and counters, even after a failed open.
    let gate = Arc::new(parent.trial(request));
    let mut sink = Device::open(gate.clone(), Generation::FIRST)?;
    let load = Load::default();
    let period = Duration::from_secs_f64(BLOCK_FRAMES.as_u64() as f64 / rate.as_f64());
    let target = FrameCount::new(2 * u64::from(rate.as_u32()));
    let mut pcm = [0.; BLOCK * 2];
    let mut signal = false;
    let began = Instant::now();
    while gate.consumed() < target {
        if parent.cancelled() {
            return Err(JobError::State);
        }
        // Do not turn a severely overloaded renderer into a long stress test.
        // Backend calls still have to return and retire before another trial.
        if began.elapsed() > Duration::from_secs(4) {
            return Err(device::error(
                "Two seconds of playback took over four seconds",
            ));
        }
        let start = Instant::now();
        let _progress = plan.render(&mut pcm, true)?;
        let elapsed = start.elapsed();
        if pcm.iter().any(|sample| !sample.is_finite()) {
            return Err(device::error("Invalid render samples"));
        }
        signal |= pcm.iter().any(|sample| *sample != 0.);
        load.record(elapsed, period);
        sink.observe_block(elapsed, period, gate.missing())?;
        sink.publish(&[0.; BLOCK * 2])?;
    }
    sink.finish()?;
    plan.stop()?;
    if !signal || gate.observed() == FrameCount::ZERO {
        return Err(device::error("No synth or callback activity"));
    }
    load.read(gate.missing()).ok_or(JobError::State)
}

pub(super) fn run(parent: &Gate) -> Result<Report, JobError> {
    if parent.cancelled() {
        return Err(JobError::State);
    }
    let available = device::discover(parent.request.endpoint)?;
    let list = candidates(parent.request, &available);
    if list.is_empty() {
        return Err(device::error("No supported calibration combinations"));
    }
    if parent.cancelled() {
        return Err(JobError::State);
    }
    let snapshot = example()?;
    evaluate(parent, list, |request| {
        let result = measure(parent, request, &snapshot);
        if let Some(reason) = device::shutdown_warning() {
            parent.record_failure(|| reason.into());
        }
        result
    })
}

fn evaluate(
    parent: &Gate,
    list: Vec<Output>,
    mut trial: impl FnMut(Output) -> Result<LoadReading, JobError>,
) -> Result<Report, JobError> {
    let mut details = Vec::new();
    let mut recommendation = None;
    let mut passing = Vec::new();
    let total = list.len();
    let mut attempt = |request: Output, confirm: bool| -> Result<bool, JobError> {
        if parent.cancelled() {
            return Err(JobError::State);
        }
        let phase = if confirm {
            "Confirming".to_owned()
        } else {
            format!("Testing {} of {total}", details.len() + 1)
        };
        // The parent tracks the run. Each device uses its own trial gate.
        *parent.details.lock().map_err(|_| JobError::State)? = format!(
            "{phase} · {} · {}",
            request.rate.label(),
            request.period.label()
        );
        let result = trial(request);
        if let Some(reason) = parent.reason() {
            return Err(device::error(reason));
        }
        if parent.cancelled() {
            return Err(JobError::State);
        }
        let rate = request.rate.value().ok_or(JobError::State)?;
        let frames = request.period.value().ok_or(JobError::State)?;
        let label = format!(
            "{}{} · {} ({:.2} ms)",
            if confirm { "Repeat · " } else { "" },
            request.rate.label(),
            request.period.label(),
            frames.as_u64() as f64 * 1000. / rate.as_f64()
        );
        match result {
            Ok(load) => {
                let passed = stable(&load);

                let p99 = load
                    .most
                    .map_or_else(|| ">200%".into(), |p| format!("≤{p}%"));
                details.push(format!(
                    "{label} · mean {:.1}% · p99 {p99} · peak {:.1}% · {} late · {} missing · {}",
                    load.percent(load.mean),
                    load.percent(load.longest),
                    load.late,
                    load.missing.as_u64(),
                    if passed { "passed" } else { "unstable" }
                ));
                Ok(passed)
            }
            Err(error) => {
                details.push(format!("{label} · {error}"));
                Ok(false)
            }
        }
    };
    for request in list {
        if attempt(request, false)? {
            passing.push(request);
        }
    }
    // Require two clean runs. Bound the total to eight two-second trials.
    for request in passing.into_iter().take(2) {
        if attempt(request, true)? {
            recommendation = Some(request);
            break;
        }
    }
    Ok(Report {
        recommendation,
        details: details.join("\n"),
    })
}

#[cfg(test)]
mod tests;
