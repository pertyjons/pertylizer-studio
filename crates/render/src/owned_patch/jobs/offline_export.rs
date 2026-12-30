//! The arrangement rendered to memory, for export and for preview.
use super::render::Rendered;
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

/// Compiles the arrangement without an audio device. Returns what it plays without.
pub fn inspect_arrangement(
    snapshot: &ProjectSnapshot,
    rate: DeviceSampleRate,
) -> std::result::Result<Option<String>, JobError> {
    let end = arrangement_end(snapshot)?;
    let (host, request) = request(snapshot, rate, end)?;
    let placements = selected_sources(snapshot, &request)?;
    let program = compile(snapshot, &placements, host, request.limits, request.mix)
        .map_err(|fault| grid_refusal::compilation(snapshot, &fault))?;
    Ok(missing(program.dispositions()))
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
) -> std::result::Result<(HostProfile, RenderRequest), JobError> {
    let (_, profile, limits) = settings(rate)?;
    let clock = limits.clock;
    let frames = sources::tempo(snapshot, profile, clock)
        .map_err(preparation)?
        .position_of(perty_engine::tempo::MusicalTick::new(end.as_u64()))
        .map_err(preparation)?;
    let request = RenderRequest {
        frames: FrameCount::new(frames.as_u64()),
        source_stop: end,
        limits,
        mix: MixPolicy::FloatHeadroom,
        transfers: SessionTransferLimits {
            session: SessionLimits {
                commands: SessionCommandCapacity::new(4).map_err(preparation)?,
                command_bytes: PreparedBytes::limit(1 << 20).map_err(preparation)?,
            },
            control_bytes: PreparedBytes::limit(128 << 20).map_err(preparation)?,
        },
    };
    Ok((profile, request))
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

pub(crate) fn settings(
    rate: DeviceSampleRate,
) -> std::result::Result<(NativeHostSettings, HostProfile, NativeLimits), JobError> {
    let source_rate = SourceSampleRate::try_from(rate).map_err(preparation)?;
    let channels = SourceChannelCount::try_from(2).map_err(preparation)?;
    let host = NativeHostSettings {
        maximum_block_size: FrameCount::new(256),
        selection: SelectionLimits::new(
            SamplerZoneCount::measured(256),
            SamplerSelectionWork::measured(100_000_000),
            PreparedBytes::measured(16 << 20),
            PreparedBytes::measured(options::SAMPLE_BYTES),
        )
        .map_err(preparation)?,
    };
    let profile = host.prepare(PcmShape::new(
        source_rate,
        channels,
        SourceFrameCount::try_from(1).map_err(preparation)?,
    ))?;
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

/// Two hours at 48 kHz. The song is held in memory until it is written.
const EXPORT_FRAMES: FrameCount = FrameCount::new(2 * 60 * 60 * 48_000);

/// The arrangement from tick zero to an exclusive end, ready to be written.
pub struct ArrangementExport(Rendered);

impl ArrangementExport {
    /// Calls `keep_going` with the percent that is done, and returns `None` when it
    /// answers no.
    pub fn render(
        snapshot: &ProjectSnapshot,
        rate: DeviceSampleRate,
        end: SongTick,
        keep_going: impl Fn(u8) -> bool,
    ) -> std::result::Result<Option<Self>, JobError> {
        let (host, options) = request(snapshot, rate, end)?;
        if options.frames == FrameCount::ZERO {
            return Err(preparation("The export has no length"));
        }
        if options.frames > EXPORT_FRAMES {
            return Err(preparation(
                "The song is too long to export. The longest is two hours at 48 kHz",
            ));
        }
        Ok(render(snapshot, host, &options, None, keep_going)?.map(Self))
    }

    pub fn stereo(&self) -> &[[f32; 2]] {
        self.0.samples.as_chunks::<2>().0
    }

    /// What the export plays without, or none when everything plays.
    pub fn missing(&self) -> Option<&str> {
        self.0.missing.as_deref()
    }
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
        let frames = options.frames.as_u64();
        if frames == 0 || frames > (128 << 20) / 8 {
            return Err(JobError::Limit(
                "arrangement preview requires 1 frame to 128 MiB of stereo audio",
            ));
        }
        let clock = sources::tempo(snapshot, host, options.limits.clock).map_err(preparation)?;
        let rendered = render(snapshot, host, &options, target, |_| !cancelled())?;
        Ok(rendered.map(|rendered| Self {
            samples: rendered.samples,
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
