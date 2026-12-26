//! Cold ALSA stream owner. CPAL 0.18.2 joins its ALSA worker in Stream::drop.
mod lease;
mod negotiate;
mod policy;
use super::output::{Frame, Gate, Generation};
use cpal::{
    SampleFormat, SupportedStreamConfigRange,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use lease::Lease;
#[cfg(test)]
use negotiate::candidates;
use negotiate::negotiate;
use perty_core::DeviceSampleRate;
use perty_engine::{quantities::EventCount, time::FrameCount};
use perty_project::authoring::jobs::{JobError, JobStage};
pub(super) use policy::RenderAheadPolicy;
use ringbuf::{
    HeapCons, HeapProd, HeapRb,
    traits::{Consumer, Observer, Producer, Split},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) fn available() -> bool {
    !BUSY.load(Ordering::Acquire) && shutdown_warning().is_none()
}

pub(super) const BLOCK_FRAMES: FrameCount = FrameCount::new(256);
pub(super) const BLOCK: usize = match BLOCK_FRAMES.as_usize() {
    Some(size) => size,
    None => 0,
};
const CAPACITY: FrameCount = FrameCount::new(8192);
const REQUESTED_PERIOD: FrameCount = FrameCount::new(256);
const MAX_PERIOD: FrameCount = FrameCount::new(2048);
const MIN_AHEAD: FrameCount = FrameCount::new(768);
const FAULTS: EventCount = EventCount::measured(256);
const HEALTHY_STEP_DOWN_BLOCKS: u32 = 64;
const MAX_AHEAD_PERIODS: u64 = 8;
const _: () = {
    assert!(BLOCK_FRAMES.as_u64().is_multiple_of(64));
    assert!(CAPACITY.as_u64() >= 3 * MAX_PERIOD.as_u64() + BLOCK_FRAMES.as_u64());
    assert!(CAPACITY.as_u64() >= MIN_AHEAD.as_u64() + BLOCK_FRAMES.as_u64());
};
pub(super) const WORKER_FAILED: &str = "Preview worker failed. The voice was discarded.";
const DISABLED: &str =
    "Audio disabled after unconfirmed shutdown or fault queue overflow. Restart Studio.";
static QUARANTINED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

pub(super) fn shutdown_warning() -> Option<&'static str> {
    QUARANTINED.load(Ordering::Acquire).then_some(DISABLED)
}

fn error(reason: impl std::fmt::Display) -> JobError {
    JobError::Preparation(format!("Audio output: {reason}"))
}

fn playback_error(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: format!("Audio output: {reason}"),
    }
}

fn preload(period: FrameCount) -> Result<FrameCount, JobError> {
    if period == FrameCount::ZERO || period > MAX_PERIOD {
        return Err(error(format!(
            "Unsupported period of {} frames",
            period.as_u64()
        )));
    }
    Ok(period
        .checked_add(period)
        .and_then(|two| two.checked_add(period))
        .ok_or(JobError::Limit("audio render ahead"))?
        .max(MIN_AHEAD))
}

// CPAL errors can own strings. Reclaim them on the cold owner.
// During an error storm there is no RT-safe destructor for excess errors.
fn queue_fault(gate: &Gate, faults: &mut HeapProd<cpal::Error>, err: cpal::Error) {
    if let Err(excess) = faults.try_push(err) {
        gate.overflow();
        std::mem::forget(excess);
    }
    gate.fault();
}

pub(super) struct Device {
    stream: Option<cpal::Stream>,
    producer: HeapProd<Frame>,
    errors: HeapCons<cpal::Error>,
    gate: Arc<Gate>,
    generation: Generation,
    pub rate: DeviceSampleRate,
    render_ahead: RenderAheadPolicy,
    playing: bool,
    _lease: Lease,
}

impl Device {
    pub fn open(gate: Arc<Gate>, generation: Generation) -> Result<Self, JobError> {
        if !cfg!(target_os = "linux") {
            return Err(error("Only Linux ALSA has a verified stream shutdown"));
        }
        if let Some(reason) = shutdown_warning() {
            return Err(error(reason));
        }
        if gate.failed() || gate.cancelled() {
            return Err(error(gate.reason().unwrap_or("Output stopped")));
        }
        let lease = Lease::acquire(gate.clone())?;
        gate.rewind();
        let host = cpal::default_host();
        if host.id().name() != "ALSA" {
            return Err(error("Unsupported audio backend"));
        }
        let device = host
            .default_output_device()
            .ok_or_else(|| error("No default device"))?;
        let ranges = device
            .supported_output_configs()
            .map_err(error)?
            .collect::<Vec<_>>();
        negotiate(lease, &ranges, |lease, config| {
            Self::build(&device, lease, config, generation)
        })
    }

    fn build(
        device: &cpal::Device,
        lease: Lease,
        config: cpal::StreamConfig,
        generation: Generation,
    ) -> Result<Self, JobError> {
        let gate = lease.gate.clone();
        let rate = DeviceSampleRate::new(config.sample_rate).map_err(error)?;
        let (producer, mut consumer) = lease.frames.clone().split();
        let (mut faults, mut errors) = lease.faults.clone().split();
        let data = gate.clone();
        let fault = gate.clone();
        let data_token = lease.token.clone();
        let fault_token = lease.token.clone();
        let stream = device
            .build_output_stream(
                config,
                move |samples: &mut [f32], _| {
                    let _lifetime = &data_token;
                    data.callback(samples, || consumer.try_pop());
                },
                move |err| {
                    let _lifetime = &fault_token;
                    queue_fault(&fault, &mut faults, err);
                },
                None,
            )
            .map_err(|err| {
                remember_failure(&gate, &mut errors);
                error(err)
            })?;
        let mut output = Self {
            stream: Some(stream),
            producer,
            errors,
            gate: gate.clone(),
            generation,
            rate,
            render_ahead: RenderAheadPolicy::for_period(REQUESTED_PERIOD)?,
            playing: false,
            _lease: lease,
        };
        let period = output
            .stream
            .as_ref()
            .ok_or(JobError::State)?
            .buffer_size()
            .map_err(error)?;
        output.render_ahead = RenderAheadPolicy::for_period(FrameCount::new(u64::from(period)))?;
        gate.admit(FrameCount::new(u64::from(period)));
        Ok(output)
    }

    #[cfg(test)]
    pub(super) fn preloading(gate: Arc<Gate>) -> Result<Self, JobError> {
        let lease = Lease::acquire(gate.clone())?;
        let (producer, _consumer) = lease.frames.clone().split();
        let (_faults, errors) = lease.faults.clone().split();
        Ok(Self {
            stream: None,
            producer,
            errors,
            gate,
            generation: Generation::FIRST,
            rate: DeviceSampleRate::DVD_QUALITY,
            render_ahead: RenderAheadPolicy::for_period(REQUESTED_PERIOD)?,
            playing: false,
            _lease: lease,
        })
    }

    pub(super) fn description(&self) -> String {
        let frames = self.gate.observed().as_u64();
        format!(
            "Connection {} · {} Hz · {frames} frames · {:.2} ms · {} missing",
            self._lease.connection.as_u64(),
            self.rate.as_u32(),
            frames as f64 * 1000. / self.rate.as_f64(),
            self.gate.missing().as_u64()
        )
    }
    pub fn playing(&self) -> bool {
        self.playing
    }

    fn healthy(&mut self) -> Result<(), JobError> {
        if self.gate.failed() {
            remember_failure(&self.gate, &mut self.errors);
            let reason = self.gate.reason().unwrap_or("Device failed");
            return Err(playback_error(reason));
        }
        Ok(())
    }

    fn timeout(&mut self) -> JobError {
        // Join the stream before choosing a fallback so an in-flight backend
        // error takes priority even between queue publication and fault().
        self.gate.fault();
        self.close();
        playback_error(
            self.gate
                .record_failure(|| "Device stopped consuming samples".to_owned()),
        )
    }

    pub fn finish(self) -> Result<(), JobError> {
        let gate = self.gate.clone();
        drop(self);
        if gate.failed() {
            return Err(playback_error(
                shutdown_warning()
                    .or_else(|| gate.reason())
                    .unwrap_or("Device failed"),
            ));
        }
        Ok(())
    }

    fn close(&mut self) {
        drop(self.stream.take());
        remember_failure(&self.gate, &mut self.errors);
    }

    pub(super) fn queued(&self) -> Result<FrameCount, JobError> {
        u64::try_from(self.producer.occupied_len())
            .map(FrameCount::new)
            .map_err(|_| JobError::State)
    }

    // After the last frame leaves the ring, feed silence for the active render-ahead
    // interval so closing the stream does not immediately discard its last period.
    pub(super) fn drain_margin(&self) -> FrameCount {
        self.render_ahead.steady_target()
    }

    /// Update the adaptive steady-state render-ahead target from the latest block's
    /// production timing, queue occupancy, and missing-frame telemetry.
    pub(super) fn observe_block(
        &mut self,
        render_elapsed: Duration,
        block_period: Duration,
        total_missing: FrameCount,
    ) -> Result<(), JobError> {
        let queued = self.queued()?;
        self.render_ahead.observe_block(
            self.playing,
            render_elapsed,
            block_period,
            queued,
            total_missing,
        );
        Ok(())
    }

    pub fn publish(&mut self, pcm: &[f32; BLOCK * 2]) -> Result<(), JobError> {
        self.healthy()?;
        if self.gate.cancelled() {
            return Ok(());
        }
        for &stereo in pcm.as_chunks::<2>().0 {
            self.producer
                .try_push(Frame {
                    generation: self.generation,
                    stereo,
                })
                .map_err(|_| playback_error("Preview queue full"))?;
        }
        let startup = self
            .render_ahead
            .startup_target()
            .as_usize()
            .ok_or(JobError::State)?;
        if !self.playing && self.producer.occupied_len() >= startup {
            self.gate.start(self.generation);
            self.stream
                .as_ref()
                .ok_or(JobError::State)?
                .play()
                .map_err(|err| playback_error(self.gate.record_failure(|| err.to_string())))?;
            self.playing = true;
        }
        let threshold = if self.playing {
            self.render_ahead
                .steady_target()
                .as_usize()
                .ok_or(JobError::State)?
        } else {
            startup
        };
        let timeout = Instant::now() + Duration::from_millis(500);
        while self.producer.occupied_len() >= threshold && !self.gate.cancelled() {
            self.healthy()?;
            if Instant::now() >= timeout {
                return Err(self.timeout());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.healthy()
    }
}

// An older press can lose its UI mailbox slot to a queued retrigger.
// Preserve the first failure even when an incompatible tail is dropped unread.
fn remember_failure(gate: &Gate, errors: &mut HeapCons<cpal::Error>) {
    if let Some(err) = errors.try_pop() {
        gate.record_failure(|| err.to_string());
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.gate.mute();
        if std::thread::panicking() {
            self.gate.record_failure(|| WORKER_FAILED.to_owned());
        }
        self.close();
    }
}

#[cfg(test)]
mod tests;
