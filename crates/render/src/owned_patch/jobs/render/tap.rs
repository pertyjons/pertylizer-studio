//! Reads one observation tap in step with an offline render.
use super::*;
use perty_engine::{
    observe::{
        Decimation, ObservationSubscriptions, TelemetryConsumer, TelemetryHandle,
        TelemetryTransport,
    },
    quantities::TapCount,
    time::QUANTUM_FRAMES,
};
use std::collections::VecDeque;

/// Frames that one call renders. A quantum more can be waiting in the tap.
const FRAMES: usize = 256 + QUANTUM_FRAMES as usize;

fn rendering(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: reason.to_string(),
    }
}

pub(super) struct Tap {
    store: ObservationSubscriptions,
    consumer: TelemetryConsumer,
    handle: TelemetryHandle,
    layout: ChannelLayout,
    /// Read from the tap and not yet handed out.
    waiting: VecDeque<[f32; 2]>,
    /// The first quantum still waits for the value a control signal starts at.
    unset: bool,
}

impl Tap {
    pub(super) fn prepare(
        snapshot: &ProjectSnapshot,
        program: &NativeProgram,
        host: &HostProfile,
        target: &ObservationTarget,
    ) -> std::result::Result<Self, JobError> {
        let map = ObservationMap::for_program(snapshot, program);
        let unavailable = || {
            preparation(
                "The compiled arrangement does not have this signal. A channel needs a placed pattern, and Mod Grid signals are left out of a project that has no room for them",
            )
        };
        let slot = map.resolve(target).ok_or_else(unavailable)?;
        let metadata = map.metadata(target).ok_or_else(unavailable)?;
        if metadata.rate.factor() != 1 {
            return Err(preparation("An oversampled signal cannot be rendered"));
        }
        let plan = program.plan();
        let mut store = ObservationSubscriptions::prepare(host, plan).map_err(preparation)?;
        let (producer, mut consumer) =
            TelemetryTransport::prepare(host, plan, TapCount::limit(1).map_err(preparation)?)
                .map_err(preparation)?;
        store.attach_telemetry(producer);
        let handle = consumer
            .subscribe(plan, slot, Decimation::Raw)
            .map_err(preparation)?;
        // The output leaves the renderer one quantum after the signals behind it.
        Ok(Self {
            store,
            consumer,
            handle,
            layout: metadata.layout,
            unset: matches!(target, ObservationTarget::ModGridSignal { .. }),
            waiting: std::iter::repeat_n([0.; 2], QUANTUM_FRAMES as usize).collect(),
        })
    }

    /// Renders one block and fills it with the tapped signal.
    pub(super) fn render(
        &mut self,
        audio: &mut SessionAudio,
        block: &mut [f32],
    ) -> std::result::Result<(), JobError> {
        let frames = block.len() / 2;
        audio
            .render_observed(
                AudioBlockMut::new(block, frames, ChannelLayout::Stereo).map_err(rendering)?,
                Some(&mut self.store),
            )
            .map_err(rendering)?;
        let mut scratch = [0.; FRAMES * 2];
        let read = self
            .consumer
            .read(self.handle, &mut scratch)
            .ok_or_else(|| rendering("The signal ended during the render"))?;
        if read.dropped != FrameCount::ZERO || read.behind != FrameCount::ZERO {
            return Err(rendering("The render lost part of the signal"));
        }
        let count = read.frames.as_usize().ok_or(JobError::State)?;
        // Silence before a sound is true, but no control signal had the value 0 there.
        if self.unset && count > 0 {
            self.waiting
                .iter_mut()
                .for_each(|value| *value = [scratch[0]; 2]);
            self.unset = false;
        }
        match self.layout {
            ChannelLayout::Mono => self
                .waiting
                .extend(scratch[..count].iter().map(|value| [*value; 2])),
            ChannelLayout::Stereo => self
                .waiting
                .extend(scratch.as_chunks::<2>().0[..count].iter().copied()),
        }
        for frame in block.as_chunks_mut::<2>().0 {
            *frame = self
                .waiting
                .pop_front()
                .ok_or_else(|| rendering("The signal is shorter than the render"))?;
            if frame.iter().any(|sample| !sample.is_finite()) {
                return Err(rendering("offline renderer produced a non-finite signal"));
            }
        }
        Ok(())
    }
}
