//! Asset conversion from immutable canonical source bytes, with no file reopening.
use super::{Context, NativeJobOptions, NativeJobResult, NativeJobs};
use perty_core::DeviceSampleRate;
use perty_project::{
    assets::{
        AssetEncoding, AssetId, CanonicalAsset, CanonicalAssetLease, PcmShape, SourceChannelCount,
        SourceFrameCount, SourceSampleRate,
    },
    authoring::{
        application::ApplicationService,
        jobs::*,
        revision::{ExpectedRevision, ProjectRevision},
    },
};
use std::io::Cursor;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaveEncoding {
    Float32,
    Pcm16,
    Pcm24,
}
#[derive(Clone, Copy)]
pub struct WaveConversionRequest {
    pub source: AssetId,
    pub source_bytes: JobBytes,
    pub pcm_bytes: JobBytes,
}
pub struct ConvertedWave {
    pub revision: ProjectRevision,
    pub original: CanonicalAssetLease,
    pub encoding: WaveEncoding,
    pub shape: PcmShape,
    /// PCM16/24 use the established signed-maximum normalization, without
    /// clamping the most-negative input. Original encoded bytes remain retained.
    pub pcm: CanonicalAsset,
}
impl JobMaterial for ConvertedWave {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        size_of::<Self>()
            .checked_add(self.original.asset().bytes().len())
            .and_then(|bytes| bytes.checked_add(self.pcm.bytes().len()))
            .map(JobBytes::new)
            .ok_or(JobError::Limit("converted wave result bytes"))
    }
}
fn conversion_error(error: impl std::fmt::Display) -> JobError {
    JobError::Execution {
        stage: JobStage::Conversion,
        message: error.to_string(),
    }
}
fn header(bytes: &[u8]) -> Result<(PcmShape, WaveEncoding), JobError> {
    let reader = hound::WavReader::new(Cursor::new(bytes)).map_err(conversion_error)?;
    let spec = reader.spec();
    let encoding = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => WaveEncoding::Float32,
        (hound::SampleFormat::Int, 16) => WaveEncoding::Pcm16,
        (hound::SampleFormat::Int, 24) => WaveEncoding::Pcm24,
        _ => {
            return Err(conversion_error(
                "unsupported WAV encoding; expected float32, PCM16 or PCM24",
            ));
        }
    };
    let channels = u32::from(spec.channels);
    if channels == 0 || reader.len() == 0 || !reader.len().is_multiple_of(channels) {
        return Err(conversion_error("invalid WAV frame geometry"));
    }
    Ok((
        PcmShape::new(
            SourceSampleRate::try_from(
                DeviceSampleRate::new(spec.sample_rate).map_err(conversion_error)?,
            )
            .map_err(conversion_error)?,
            SourceChannelCount::try_from(channels).map_err(conversion_error)?,
            SourceFrameCount::try_from(u64::from(reader.len() / channels))
                .map_err(conversion_error)?,
        ),
        encoding,
    ))
}
fn pcm_bytes(shape: PcmShape) -> Result<usize, JobError> {
    shape
        .frames()
        .as_u64()
        .checked_mul(u64::from(shape.channels().as_u32()))
        .and_then(|samples| samples.checked_mul(4))
        .and_then(|bytes| bytes.checked_add(24))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or(JobError::Limit("converted PCM bytes"))
}
pub fn admit<P>(
    jobs: &mut NativeJobs,
    service: &ApplicationService<P>,
    expected: ExpectedRevision,
    request: WaveConversionRequest,
) -> Result<JobId, JobError> {
    let read = service.read();
    let snapshot = read.snapshot();
    if snapshot.revision().expected() != expected {
        return Err(JobError::Revision);
    }
    let source = snapshot
        .assets()
        .lease(request.source, AssetEncoding::SourceBytesV1)
        .map_err(conversion_error)?;
    let source_size = source.asset().bytes().len();
    if source_size > request.source_bytes.get() {
        return Err(JobError::Limit("conversion source bytes"));
    }
    let (shape, _) = header(source.asset().bytes())?;
    let pcm_size = pcm_bytes(shape)?;
    if pcm_size > request.pcm_bytes.get() {
        return Err(JobError::Limit("converted PCM bytes"));
    }
    let result_bytes = size_of::<NativeJobResult>()
        .checked_add(size_of::<ConvertedWave>())
        .and_then(|bytes| bytes.checked_add(source_size))
        .and_then(|bytes| bytes.checked_add(pcm_size))
        .ok_or(JobError::Limit("conversion result bytes"))?;
    jobs.admit_canonical(
        service,
        expected,
        JobRequest {
            options: NativeJobOptions::WaveConversion(request),
            result_reservation: JobBytes::new(result_bytes),
            items: WorkCount::new(1),
            frames: WorkCount::new(
                usize::try_from(shape.frames().as_u64()).map_err(conversion_error)?,
            ),
            outputs: Vec::new(),
        },
        super::run,
    )
}
fn exact_pcm24(value: i32) -> Result<f32, JobError> {
    if !(-8_388_608..=8_388_607).contains(&value) {
        return Err(conversion_error("invalid PCM24 value"));
    }
    let high = i16::try_from(value >> 8).map_err(conversion_error)?;
    let low = u8::try_from(value & 255).map_err(conversion_error)?;
    Ok(f32::from(high) * 256.0 + f32::from(low))
}
pub(super) fn run(
    context: &Context,
    request: WaveConversionRequest,
) -> Result<ConvertedWave, JobError> {
    context.checkpoint()?;
    let capture = context.capture()?;
    let JobCapture::Canonical(snapshot) = capture.as_ref() else {
        return Err(JobError::State);
    };
    let source = snapshot
        .assets()
        .lease(request.source, AssetEncoding::SourceBytesV1)
        .map_err(conversion_error)?;
    if source.asset().bytes().len() > request.source_bytes.get() {
        return Err(JobError::Limit("conversion source bytes"));
    }
    let (shape, encoding) = header(source.asset().bytes())?;
    if pcm_bytes(shape)? > request.pcm_bytes.get() {
        return Err(JobError::Limit("converted PCM bytes"));
    }
    let mut reader =
        hound::WavReader::new(Cursor::new(source.asset().bytes())).map_err(conversion_error)?;
    let count = usize::try_from(reader.len()).map_err(conversion_error)?;
    let channels = usize::try_from(shape.channels().as_u32()).map_err(conversion_error)?;
    let total = usize::try_from(shape.frames().as_u64()).map_err(conversion_error)?;
    context.progress(JobProgress {
        stage: JobStage::Conversion,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(0),
        total: Some(WorkCount::new(total)),
    })?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(count).map_err(conversion_error)?;
    for index in 0..count {
        if index.is_multiple_of(512) {
            context.progress(JobProgress {
                stage: JobStage::Conversion,
                unit: WorkUnit::Frames,
                completed: WorkCount::new(index / channels),
                total: Some(WorkCount::new(total)),
            })?;
        }
        let sample = match encoding {
            WaveEncoding::Float32 => reader
                .samples::<f32>()
                .next()
                .ok_or_else(|| conversion_error("truncated float WAV"))?
                .map_err(conversion_error)?,
            WaveEncoding::Pcm16 => {
                f32::from(
                    reader
                        .samples::<i16>()
                        .next()
                        .ok_or_else(|| conversion_error("truncated PCM16 WAV"))?
                        .map_err(conversion_error)?,
                ) / f32::from(i16::MAX)
            }
            WaveEncoding::Pcm24 => {
                exact_pcm24(
                    reader
                        .samples::<i32>()
                        .next()
                        .ok_or_else(|| conversion_error("truncated PCM24 WAV"))?
                        .map_err(conversion_error)?,
                )? / 8_388_607.0
            }
        };
        if !sample.is_finite() {
            return Err(conversion_error("non-finite decoded WAV sample"));
        }
        samples.push(sample);
    }
    context.checkpoint()?;
    let pcm = CanonicalAsset::from_pcm(shape, &samples).map_err(conversion_error)?;
    context.progress(JobProgress {
        stage: JobStage::Conversion,
        unit: WorkUnit::Frames,
        completed: WorkCount::new(total),
        total: Some(WorkCount::new(total)),
    })?;
    Ok(ConvertedWave {
        revision: snapshot.revision(),
        original: source,
        encoding,
        shape,
        pcm,
    })
}
