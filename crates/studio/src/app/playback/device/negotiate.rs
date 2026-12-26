//! Chooses a supported stream configuration.
use super::*;

use super::super::settings::{Output, Rate};
#[cfg(test)]
pub(super) fn candidates(
    ranges: &[SupportedStreamConfigRange],
) -> Result<Vec<cpal::StreamConfig>, JobError> {
    choices(ranges, Output::default())
}
pub(super) fn choices(
    ranges: &[SupportedStreamConfigRange],
    request: Output,
) -> Result<Vec<cpal::StreamConfig>, JobError> {
    let requested = u32::try_from(REQUESTED_PERIOD.as_u64()).map_err(error)?;
    let mut configs = Vec::new();
    for rate in Rate::ALL.into_iter().filter_map(Rate::value) {
        if request.rate.value().is_some_and(|wanted| wanted != rate) {
            continue;
        }
        for range in ranges {
            if range.channels() != 2 || range.sample_format() != SampleFormat::F32 {
                continue;
            }
            if let Some(config) = range.try_with_sample_rate(rate.as_u32()) {
                use cpal::BufferSize::{Default, Fixed};
                let sizes = if let Some(frames) = request.period.value() {
                    let size = u32::try_from(frames.as_u64()).map_err(error)?;
                    if frames > MAX_PERIOD
                        || matches!(*range.buffer_size(),cpal::SupportedBufferSize::Range{min,max} if !(min..=max).contains(&size))
                    {
                        continue;
                    }
                    [Fixed(size); 2]
                } else {
                    match *range.buffer_size() {
                        cpal::SupportedBufferSize::Range { min, max } => {
                            if min > max || max == 0 || u64::from(min) > MAX_PERIOD.as_u64() {
                                continue;
                            }
                            [Fixed(requested.clamp(min, max)), Default]
                        }
                        cpal::SupportedBufferSize::Unknown => [Default, Fixed(requested)],
                    }
                };
                for buffer_size in sizes {
                    let selected = cpal::StreamConfig {
                        buffer_size,
                        ..config.config()
                    };
                    if !configs.contains(&selected) {
                        configs.push(selected);
                    }
                }
            }
        }
    }
    if configs.is_empty() {
        return Err(error(
            "Need stereo float32 at 44.1, 48 or 96 kHz with a supported period",
        ));
    }
    Ok(configs)
}

// A backend may reject an advertised size or choose an unusable default.
// Each failed trial must retire both callbacks before a fresh queue is built.
pub(super) fn negotiate<T>(
    mut lease: Lease,
    ranges: &[SupportedStreamConfigRange],
    mut build: impl FnMut(Lease, cpal::StreamConfig) -> Result<T, JobError>,
) -> Result<T, JobError> {
    let mut configs = choices(ranges, lease.gate.request)?.into_iter().peekable();
    let gate = lease.gate.clone();
    while let Some(config) = configs.next() {
        if gate.cancelled() || gate.failed() {
            return Err(error(gate.reason().unwrap_or("Output stopped")));
        }
        let failure = match build(lease, config) {
            Ok(output) => return Ok(output),
            Err(failure) => failure,
        };
        if let Some(reason) = shutdown_warning() {
            return Err(error(reason));
        }
        if gate.failed() {
            return Err(gate.reason().map_or(failure, error));
        }
        if configs.peek().is_none() || gate.cancelled() {
            return Err(failure);
        }
        lease = Lease::acquire(gate.clone())?;
    }
    Err(JobError::State)
}
