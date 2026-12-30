//! What a job renders and the host it runs on.
use super::*;
use perty_engine::{
    profile::{HostCapabilities, RenderLimits},
    quantities::EventCount,
};

#[derive(Clone, Copy)]
pub enum AudioJobKind {
    Render,
    Analyze,
    ExportWav,
    ExportNewWav,
}

#[derive(Clone, Copy)]
#[must_use]
pub struct ResultQualificationCount(usize);

impl ResultQualificationCount {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }
    pub(super) const fn get(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy)]
pub struct NativeHostSettings {
    pub maximum_block_size: FrameCount,
    pub selection: SelectionLimits,
}

impl NativeHostSettings {
    /// The profile for the default limits of the engine.
    fn prepare_defaults(self, shape: PcmShape) -> std::result::Result<HostProfile, JobError> {
        let requested = shape.rate().as_device_rate().as_f32();
        let range = perty_engine::quantities::SampleRateRange::engine_supported();
        if requested < range.minimum().as_f32() || requested > range.maximum().as_f32() {
            return Err(JobError::Preparation(format!(
                "LIMIT-0004: requested {} Hz; supported range {}..={} Hz",
                shape.rate().as_device_rate().as_u32(),
                range.minimum().as_f32(),
                range.maximum().as_f32(),
            )));
        }
        if shape.channels().as_u32() != 2 {
            return Err(JobError::Preparation(
                "offline native output requires two channels".into(),
            ));
        }
        // No HostProfile exists for this request until its rate and format pass.
        let rate = perty_engine::quantities::SampleRate::new(requested).map_err(preparation)?;
        let capabilities =
            HostCapabilities::offline(rate, self.maximum_block_size, ChannelLayout::Stereo)
                .map_err(preparation)?;
        let limits = RenderLimits::engine_defaults(capabilities).map_err(preparation)?;
        HostProfile::new(capabilities, limits)
            .map(|profile| profile.with_sampler_selection(self.selection))
            .map_err(preparation)
    }

    /// The profile for everything that plays or is exported, with room for large songs:
    /// more notes and controls at once and more meters than the default.
    pub(in super::super) fn prepare(
        self,
        shape: PcmShape,
    ) -> std::result::Result<HostProfile, JobError> {
        let base = self.prepare_defaults(shape)?;
        let defaults = base.limits();
        let events_default = defaults.events();
        let shares_default = events_default.shares();
        // Note starts, note ends and automation of the whole song in one quantum.
        let compiled_share = EventCount::limit(1_024).map_err(preparation)?;
        // One for each control of the plan when playback starts or seeks.
        let session_share = compiled_share;
        let extra = |new: EventCount, old: EventCount| new.get().saturating_sub(old.get());
        let more = extra(compiled_share, shares_default.compiled_event_share())
            .checked_add(extra(session_share, shares_default.session_event_share()))
            .ok_or(JobError::Limit("max_events_per_quantum"))?;
        let max_events = EventCount::limit(
            events_default
                .max_events_per_quantum()
                .get()
                .checked_add(more)
                .ok_or(JobError::Limit("max_events_per_quantum"))?,
        )
        .map_err(preparation)?;
        let shares = perty_engine::profile::ProducerShares::new(
            compiled_share,
            shares_default.authored_runtime_event_share(),
            shares_default.live_event_share(),
            session_share,
            shares_default.internal_event_share(),
            shares_default.release_event_share(),
            shares_default.release_hold_capacity(),
        )
        .map_err(preparation)?;
        let quanta = base
            .capabilities()
            .max_quanta_per_callback()
            .map_err(preparation)?;
        let scheduled = compiled_share
            .checked_over(quanta)
            .and_then(|floor| floor.checked_add(EventCount::limit(4_096).ok()?))
            .ok_or(JobError::Limit("max_scheduled_events_in_flight"))?;
        let events = perty_engine::profile::EventLimits::new(
            max_events,
            events_default.max_note_expansion_per_tick(),
            scheduled,
            events_default.forward_event_horizon(),
            events_default.queues(),
            shares,
        )
        .map_err(preparation)?;
        let observation = perty_engine::profile::ObservationLimits::new(
            perty_engine::quantities::TapCount::limit(2_048).map_err(preparation)?,
            defaults.observation().telemetry_ring_frames(),
            defaults.observation().analyzer_fft_size(),
        )
        .map_err(preparation)?;
        // The room for events above needs more scratch than the default.
        let memory = perty_engine::profile::MemoryLimits::new(
            defaults.memory().prepared_immutable_bytes(),
            defaults.memory().mutable_state_bytes(),
            PreparedBytes::limit(128 * 1024 * 1024).map_err(preparation)?,
        )
        .map_err(preparation)?;
        let limits = perty_engine::profile::RenderLimits::new(
            defaults.stream(),
            defaults.graph(),
            defaults.voices(),
            events,
            observation,
            defaults.mixing(),
            memory,
            defaults.script(),
            defaults.recording(),
            defaults.cost(),
        )
        .map_err(preparation)?;
        HostProfile::new(base.capabilities(), limits)
            .map(|profile| profile.with_sampler_selection(self.selection))
            .map_err(preparation)
    }
}

pub struct NativeJobRequest {
    pub kind: AudioJobKind,
    pub shape: PcmShape,
    pub source_stop: SongTick,
    pub host: NativeHostSettings,
    pub limits: NativeLimits,
    pub mix: MixPolicy,
    pub transfers: SessionTransferLimits,
    pub qualifications: ResultQualificationCount,
    pub destination: Option<std::path::PathBuf>,
    #[cfg(test)]
    pub(super) probe: NativeJobProbe,
}

#[cfg(test)]
pub(super) enum NativeJobProbe {
    None,
    PauseAfterFirstBlock,
}

pub struct NativeAudioOptions {
    pub(super) request: NativeJobRequest,
    pub(super) host: HostProfile,
}

impl NativeAudioOptions {
    pub const fn kind(&self) -> AudioJobKind {
        self.request.kind
    }

    pub const fn source_stop(&self) -> SongTick {
        self.request.source_stop
    }
}

pub enum NativeJobOptions {
    Audio(Box<NativeAudioOptions>),
    WaveConversion(conversion::WaveConversionRequest),
    PatternAnalysis(pattern_jobs::PatternAudioJobRequest),
    PatternSvg(pattern_jobs::PatternSvgJobRequest),
}

impl JobMaterial for NativeJobOptions {
    fn retained_bytes(&self) -> std::result::Result<JobBytes, JobError> {
        let (body, path_bytes) = match self {
            Self::Audio(options) => (
                size_of::<NativeAudioOptions>(),
                options
                    .request
                    .destination
                    .as_ref()
                    .map_or(0, |path| path.as_os_str().len()),
            ),
            Self::WaveConversion(_) => (0, 0),
            Self::PatternAnalysis(req) => (req.retained_bytes()?.get(), 0),
            Self::PatternSvg(req) => (req.retained_bytes()?.get(), 0),
        };
        size_of::<Self>()
            .checked_add(body)
            .ok_or(JobError::Limit("native options bytes"))?
            .checked_add(path_bytes)
            .map(JobBytes::new)
            .ok_or(JobError::Limit("native options bytes"))
    }
}
