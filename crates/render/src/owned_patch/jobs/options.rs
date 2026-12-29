//! What a job renders and the host it runs on.
use super::*;
use perty_engine::profile::{HostCapabilities, RenderLimits};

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
    /// Prepare a `HostProfile` for single-instrument audition with
    /// `RenderLimits::engine_defaults` (128 session events, 128 observation taps, 16 MiB scratch).
    pub(in super::super) fn prepare_audition(
        self,
        shape: PcmShape,
    ) -> std::result::Result<HostProfile, JobError> {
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

    /// Prepare a `HostProfile` for full multi-instrument arrangements (live playback,
    /// inspection, and WAV export) with host-sized observation, session-event, and scratch
    /// budgets above `RenderLimits::engine_defaults`.
    pub(super) fn prepare(self, shape: PcmShape) -> std::result::Result<HostProfile, JobError> {
        let base = self.prepare_audition(shape)?;
        let defaults = base.limits();
        let events_default = defaults.events();
        let shares_default = events_default.shares();
        let session_share =
            perty_engine::quantities::EventCount::limit(1_024).map_err(preparation)?;
        let extra_session = session_share
            .get()
            .saturating_sub(shares_default.session_event_share().get());
        let max_events = perty_engine::quantities::EventCount::limit(
            events_default
                .max_events_per_quantum()
                .get()
                .checked_add(extra_session)
                .ok_or(JobError::Limit("max_events_per_quantum"))?,
        )
        .map_err(preparation)?;
        let shares = perty_engine::profile::ProducerShares::new(
            shares_default.compiled_event_share(),
            shares_default.authored_runtime_event_share(),
            shares_default.live_event_share(),
            session_share,
            shares_default.internal_event_share(),
            shares_default.release_event_share(),
            shares_default.release_hold_capacity(),
        )
        .map_err(preparation)?;
        let events = perty_engine::profile::EventLimits::new(
            max_events,
            events_default.max_note_expansion_per_tick(),
            events_default.max_scheduled_events_in_flight(),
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
        // Scale scratch ceiling by 4× (64 MiB vs 16 MiB) so linear event/timed-control scratch
        // growth from the 3.49× higher `max_events_per_quantum` cap (360 -> 1,256) never reduces
        // scratch headroom for existing callers with larger block sizes.
        let memory = perty_engine::profile::MemoryLimits::new(
            defaults.memory().prepared_immutable_bytes(),
            defaults.memory().mutable_state_bytes(),
            PreparedBytes::limit(64 * 1024 * 1024).map_err(preparation)?,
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
