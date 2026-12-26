//! Build a bounded stereo WAV request at the requested device rate.
mod tap;
use super::*;
use perty_core::DeviceSampleRate;
use perty_engine::{
    host::session::{SessionCommandCapacity, SessionLimits},
    schedule::exact::notes::ExactNoteEventCount,
    tempo::projection::{ProjectionInputCount, ProjectionWork},
};
use perty_project::{
    assets::{SourceChannelCount, SourceFrameCount, SourceSampleRate},
    note_grid::NoteGridAnalysisLimits,
};

/// Render from project tick zero through the requested exclusive end. The
/// destination is acquired by the registry and published only if still vacant.
pub fn admit_wav<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    destination: &perty_project::authoring::save::SavePath,
    rate: DeviceSampleRate,
    end: SongTick,
) -> std::result::Result<JobId, JobError> {
    let read = service.read();
    let snapshot = read.snapshot();
    if snapshot.revision().expected() != expected {
        return Err(JobError::Revision);
    }
    let (_, mut request) = request(snapshot, rate, end)?;
    request.destination = Some(destination.as_path().into());
    admit(jobs, service, expected, request)
}

/// Render and measure peak/RMS/PCM digest from project tick zero through the
/// requested exclusive end without writing any output file.
pub fn admit_arrangement_analysis<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    rate: DeviceSampleRate,
    end: SongTick,
) -> std::result::Result<JobId, JobError> {
    let read = service.read();
    let snapshot = read.snapshot();
    if snapshot.revision().expected() != expected {
        return Err(JobError::Revision);
    }
    let (_, mut request) = request(snapshot, rate, end)?;
    request.kind = AudioJobKind::Analyze;
    request.destination = None;
    admit(jobs, service, expected, request)
}

/// Compile the accepted native capture without opening an audio device.
pub fn inspect_arrangement(
    snapshot: &ProjectSnapshot,
    rate: DeviceSampleRate,
) -> std::result::Result<(), JobError> {
    let end = arrangement_end(snapshot)?;
    let (host, request) = request(snapshot, rate, end)?;
    let placements = selected_sources(snapshot, &request)?;
    let _program = compile(snapshot, &placements, host, request.limits, request.mix)
        .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
    Ok(())
}

pub fn arrangement_end(snapshot: &ProjectSnapshot) -> std::result::Result<SongTick, JobError> {
    let data = snapshot.document().data();
    let mut end = 0;
    for placement in &data.placements {
        let (start, span) = match placement {
            Placement::Pattern(p) => {
                let pattern = data
                    .patterns
                    .iter()
                    .find(|row| row.id == p.pattern)
                    .ok_or_else(|| preparation("unknown placed pattern"))?;
                let span = p
                    .length_override
                    .map_or(pattern.length.as_u64(), |length| length.as_u64());
                (p.start, span)
            }
            Placement::Automation(a) => {
                let clip = data
                    .automation_clips
                    .iter()
                    .find(|row| row.id == a.clip)
                    .ok_or_else(|| preparation("unknown placed automation clip"))?;
                let span = a
                    .length_override
                    .map_or(clip.length.as_u64(), |length| length.as_u64());
                (a.start, span)
            }
        };
        end = end.max(
            start
                .as_u64()
                .checked_add(span)
                .ok_or(JobError::Limit("placement end tick"))?,
        );
    }
    if end == 0 {
        return Err(preparation("the arrangement has no placed patterns"));
    }
    Ok(SongTick::new(end))
}

pub(super) fn request(
    snapshot: &ProjectSnapshot,
    rate: DeviceSampleRate,
    end: SongTick,
) -> std::result::Result<(HostProfile, NativeJobRequest), JobError> {
    let (host, profile, limits) = settings(rate)?;
    let source_rate = SourceSampleRate::try_from(rate).map_err(preparation)?;
    let channels = SourceChannelCount::try_from(2).map_err(preparation)?;
    let clock = limits.clock;
    let frames = sources::tempo(snapshot, profile, clock)
        .map_err(preparation)?
        .position_of(perty_engine::tempo::MusicalTick::new(end.as_u64()))
        .map_err(preparation)?;
    let request = NativeJobRequest {
        kind: AudioJobKind::ExportNewWav,
        shape: PcmShape::new(
            source_rate,
            channels,
            SourceFrameCount::try_from(frames.as_u64()).map_err(preparation)?,
        ),
        source_stop: end,
        host,
        limits,
        mix: MixPolicy::FloatHeadroom,
        transfers: SessionTransferLimits {
            session: SessionLimits {
                commands: SessionCommandCapacity::new(4).map_err(preparation)?,
                command_bytes: PreparedBytes::limit(1 << 20).map_err(preparation)?,
            },
            control_bytes: PreparedBytes::limit(128 << 20).map_err(preparation)?,
        },
        qualifications: ResultQualificationCount::new(4096),
        destination: None,
        #[cfg(test)]
        probe: NativeJobProbe::None,
    };
    Ok((profile, request))
}

pub(super) fn settings(
    rate: DeviceSampleRate,
) -> std::result::Result<(NativeHostSettings, HostProfile, NativeLimits), JobError> {
    settings_with(rate, NativeHostSettings::prepare)
}

pub(crate) fn audition_settings(
    rate: DeviceSampleRate,
) -> std::result::Result<(NativeHostSettings, HostProfile, NativeLimits), JobError> {
    settings_with(rate, NativeHostSettings::prepare_audition)
}

pub(crate) fn pattern_source_limits()
-> std::result::Result<(NoteTransformLimits, NoteClockSegmentCount), JobError> {
    Ok((
        NoteTransformLimits {
            graph: NoteGridAnalysisLimits {
                nodes: 4096.try_into().map_err(preparation)?,
                edges: 8192.try_into().map_err(preparation)?,
            },
            sources: NoteSourceCount::new(65_536),
            material: NoteMaterialCount::new(65_536),
            work: NoteTransformWork::new(16_000_000),
        },
        NoteClockSegmentCount::new(4096),
    ))
}

fn settings_with(
    rate: DeviceSampleRate,
    prepare_profile: fn(NativeHostSettings, PcmShape) -> std::result::Result<HostProfile, JobError>,
) -> std::result::Result<(NativeHostSettings, HostProfile, NativeLimits), JobError> {
    let source_rate = SourceSampleRate::try_from(rate).map_err(preparation)?;
    let channels = SourceChannelCount::try_from(2).map_err(preparation)?;
    let host = NativeHostSettings {
        maximum_block_size: FrameCount::new(256),
        selection: SelectionLimits::new(
            SamplerZoneCount::measured(256),
            SamplerSelectionWork::measured(100_000_000),
            PreparedBytes::measured(16 << 20),
            PreparedBytes::measured(128 << 20),
        )
        .map_err(preparation)?,
    };
    let profile = prepare_profile(
        host,
        PcmShape::new(
            source_rate,
            channels,
            SourceFrameCount::try_from(1).map_err(preparation)?,
        ),
    )?;
    let (source, clock) = pattern_source_limits()?;
    let limits = NativeLimits {
        passes: SourcePassCount::new(4096),
        graph_nodes: NodeCount::measured(4096),
        graph_edges: EdgeCount::measured(8192),
        source,
        clock,
        projection: ProjectionLimits {
            inputs: ProjectionInputCount::new(65_536),
            work: ProjectionWork::new(16_000_000),
        },
        notes: ExactNoteBuildLimits {
            events: ExactNoteEventCount::new(131_072),
            work: ProjectionWork::new(16_000_000),
        },
        pcm: PreparedBytes::measured(128 << 20),
        pcm_profile: sampler_core_bridge::preparation_profile(profile).map_err(preparation)?,
    };
    Ok((host, profile, limits))
}

/// Cold, bounded capture of one pass. Uses the same stereo blocks, clock and
/// exclusive end as WAV export. Playback can wrap without rebuilding the graph.
pub struct ArrangementPreview {
    samples: Vec<f32>,
    clock: perty_engine::tempo::TempoMap,
    end: SongTick,
}

impl ArrangementPreview {
    /// Returns None when the owner cancels preparation.
    pub fn prepare(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
        cancelled: impl Fn() -> bool,
    ) -> std::result::Result<Option<Self>, JobError> {
        Self::render(snapshot, rate, None, cancelled)
    }

    /// Captures one signal of the arrangement instead of its output, in step with
    /// [`Self::prepare`]. A mono signal fills both sides.
    pub fn prepare_at(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
        target: &ObservationTarget,
        cancelled: impl Fn() -> bool,
    ) -> std::result::Result<Option<Self>, JobError> {
        Self::render(snapshot, rate, Some(target), cancelled)
    }

    fn render(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
        target: Option<&ObservationTarget>,
        cancelled: impl Fn() -> bool,
    ) -> std::result::Result<Option<Self>, JobError> {
        let end = arrangement_end(snapshot)?;
        let (host, options) = request(snapshot, rate, end)?;
        let frames = options.shape.frames().as_u64();
        if frames == 0 || frames > (128 << 20) / 8 {
            return Err(JobError::Limit(
                "arrangement preview requires 1 frame to 128 MiB of stereo audio",
            ));
        }
        let count = usize::try_from(frames * 2).map_err(preparation)?;
        let placements = selected_sources(snapshot, &options)?;
        if cancelled() {
            return Ok(None);
        }
        let program = compile(snapshot, &placements, host, options.limits, options.mix)
            .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
        if program.dispositions().len() > options.qualifications.get() {
            return Err(JobError::Limit("native result qualifications"));
        }
        if cancelled() {
            return Ok(None);
        }
        let clock = sources::tempo(snapshot, host, options.limits.clock).map_err(preparation)?;
        let (_control, mut audio) = start_exact(&program, host, options.transfers)?;
        let mut tap = target
            .map(|target| tap::Tap::prepare(snapshot, &program, &host, target))
            .transpose()?;
        let mut samples = Vec::new();
        samples.try_reserve_exact(count).map_err(preparation)?;
        let mut buffer = [0.; 512];
        while samples.len() < count {
            if cancelled() {
                return Ok(None);
            }
            let n = (count - samples.len()).min(buffer.len());
            match &mut tap {
                Some(tap) => tap.render(&mut audio, &mut buffer[..n])?,
                None => render_block(&mut audio, &mut buffer[..n])?,
            }
            samples.extend_from_slice(&buffer[..n]);
        }
        Ok(Some(Self {
            samples,
            clock,
            end,
        }))
    }

    pub fn stereo(&self) -> &[[f32; 2]] {
        self.samples.as_chunks::<2>().0
    }

    /// The frame where a tick starts on the export clock.
    pub fn frame(&self, tick: SongTick) -> std::result::Result<FrameCount, JobError> {
        let at = self
            .clock
            .position_of(perty_engine::tempo::MusicalTick::new(tick.as_u64()))
            .map_err(preparation)?;
        Ok(FrameCount::new(at.as_u64()))
    }

    /// Invert the export clock, including tempo ramps and rounded frame boundaries.
    pub fn position(&self, frame: FrameCount) -> std::result::Result<SongTick, JobError> {
        let mut lower = 0;
        let mut upper = self.end.as_u64();
        while upper - lower > 1 {
            let mid = lower + (upper - lower) / 2;
            let at = self
                .clock
                .position_of(perty_engine::tempo::MusicalTick::new(mid))
                .map_err(preparation)?;
            if at.as_u64() <= frame.as_u64() {
                lower = mid;
            } else {
                upper = mid;
            }
        }
        Ok(SongTick::new(lower))
    }
}
