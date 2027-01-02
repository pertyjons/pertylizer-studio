//! Device-free preview of one captured instrument, for a key or a chord. Cold host only.
mod controls;
mod input;
mod prepare;
mod render;
mod samplers;
use super::{
    JobError, JobStage, MidiVelocityByte,
    expression::Controllers,
    grid_refusal,
    handover::Handover,
    live_parameters::{Dial, LiveParameterTable, LiveParameterTarget, ParameterValue},
    observation::ObservationMap,
    offline_export, preparation,
    settings::SettingsBase,
};
use crate::owned_patch::{GraphRoute, MixPolicy, compile_route, fault::playback_warnings, sources};
pub use controls::LiveControls;
use perty_core::{
    midi::{MidiChannel, MidiNote},
    units::{DeviceSampleRate, Semitones},
};
use perty_engine::{
    host::{
        ConnectionGeneration,
        live::{AuditionId, AuditionOutcome, LiveInputError, LiveInputStream, UpdateVersion},
    },
    midi_input::Midi1Input,
    observe::{ObservationSubscriptions, TelemetryConsumer, TelemetryTransport},
    plan::CompiledPlan,
    profile::HostProfile,
    quantities::{ChannelLayout, EventCount, PreparedBytes, TapCount, VoiceCount},
    render::AudioBlockMut,
};
use perty_project::{
    authoring::revision::{ProjectRevision, ProjectSnapshot},
    identity::InstrumentId,
    sampling::KeyRange,
};
use prepare::{check_pitch, mapped_key};
use std::collections::VecDeque;

const HOST_BYTES: PreparedBytes = PreparedBytes::measured(128 << 20);
/// Keys that can be held at once, and events that can wait for one block.
const KEYS: EventCount = EventCount::measured(32);

/// Owns the sole live producer. The caller supplies interleaved stereo buffers.
/// Discard the preview on any rendering or admission failure.
#[must_use]
pub struct Audition {
    stream: LiveInputStream,
    settings: SettingsBase,
    handover: Option<Handover>,
    instrument: InstrumentId,
    host: HostProfile,
    observation: ObservationMap,
    samplers: Vec<samplers::Sampler>,
    observers: Option<ObservationSubscriptions>,
    source: ConnectionGeneration,
    key: MidiNote,
    range: KeyRange,
    transpose: Semitones,
    tuning: perty_engine::tuning::PreparedTuning,
    rate: DeviceSampleRate,
    voices: VoiceCount,
    params: LiveParameterTable,
    unavailable: Vec<String>,
    version: Option<UpdateVersion>,
    last: Option<AuditionId>,
    edges: Vec<Option<AuditionId>>,
    onset: Option<AuditionId>,
    release: Option<AuditionId>,
    held: bool,
    /// The channel of the first key, and how hard it was pressed.
    channel: MidiChannel,
    velocity: MidiVelocityByte,
    controllers: Controllers,
    /// Mapped keys held besides the first one, in the order they were pressed.
    chord: Vec<(MidiChannel, MidiNote, MidiVelocityByte)>,
    /// Chord edges that no block has taken yet, in order.
    waiting: VecDeque<[u8; 3]>,
    /// Chord edges in the stream.
    extras: Vec<Option<AuditionId>>,
    /// Whether this press became a chord, whose keys can compete for voices.
    chorded: bool,
}

fn rendering(reason: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Rendering,
        message: reason.to_string(),
    }
}

impl Audition {
    pub const fn voices(&self) -> VoiceCount {
        self.voices
    }

    /// Compiled Sound Core plan backing this instrument audition.
    #[must_use]
    pub fn plan(&self) -> &CompiledPlan {
        self.stream.shared_plan()
    }

    /// Resolved authored-to-tap map for this instrument audition.
    pub fn observation(&self) -> &ObservationMap {
        &self.observation
    }

    /// Arm lock-free cross-thread telemetry streaming over this audition's declared taps.
    pub fn enable_telemetry(
        &mut self,
        slot_capacity: TapCount,
    ) -> Result<TelemetryConsumer, JobError> {
        let mut store = ObservationSubscriptions::prepare(&self.host, self.stream.shared_plan())
            .map_err(preparation)?;
        let (producer, consumer) =
            TelemetryTransport::prepare(&self.host, self.stream.shared_plan(), slot_capacity)
                .map_err(preparation)?;
        store.attach_telemetry(producer);
        self.observers = Some(store);
        Ok(consumer)
    }

    /// Terminal cancellation by the sole render owner, after stopping its render loop.
    pub fn interrupt(mut self) -> Result<(), JobError> {
        self.cancel_pending()
    }
}

// Audition is a cold owner. Failed sends, render errors and unwinding can
// bypass explicit retirement while an earlier edge is still outstanding.
impl Drop for Audition {
    fn drop(&mut self) {
        if (self.onset.is_some() || self.release.is_some() || !self.extras.is_empty())
            && let Err(error) = self.cancel_pending()
        {
            eprintln!("Preview cancellation failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests;

impl Audition {
    /// Mapped key and tuned fundamental of the prepared manual preview.
    pub const fn expected_pitch(&self) -> (MidiNote, perty_core::units::Hertz) {
        (self.key, self.tuning.frequency_of(self.key))
    }
}
