//! What a job produces.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq)]
#[must_use]
pub struct SignalMagnitude(pub(super) f64);

impl SignalMagnitude {
    pub(super) fn new(value: f64) -> std::result::Result<Self, JobError> {
        if value.is_finite() && value >= 0.0 {
            Ok(Self(value))
        } else {
            Err(JobError::Execution {
                stage: JobStage::Analysis,
                message: "non-finite audio magnitude".into(),
            })
        }
    }

    pub const fn as_f64(self) -> f64 {
        self.0
    }
}

pub enum NativeJobOutput {
    Render(Vec<f32>),
    Export(wav::WavArtifact),
    Analysis {
        peak: SignalMagnitude,
        rms: SignalMagnitude,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineRenderer {
    NativeExact,
}

pub struct NativeAudioResult {
    pub revision: ProjectRevision,
    pub renderer: OfflineRenderer,
    pub shape: PcmShape,
    pub mix: MixPolicy,
    /// SHA-256 over interleaved IEEE float32 little-endian samples.
    pub digest: OutputDigest,
    pub qualifications: Vec<Disposition>,
    pub output: NativeJobOutput,
}

impl NativeAudioResult {
    /// What the result plays without, or none when everything plays.
    #[must_use]
    pub fn missing(&self) -> Option<String> {
        missing(&self.qualifications)
    }
}

impl JobMaterial for NativeAudioResult {
    fn retained_bytes(&self) -> std::result::Result<JobBytes, JobError> {
        let samples = match &self.output {
            NativeJobOutput::Render(samples) => samples.capacity(),
            NativeJobOutput::Analysis { .. } | NativeJobOutput::Export(_) => 0,
        };
        samples
            .checked_mul(size_of::<f32>())
            .and_then(|bytes| {
                self.qualifications
                    .capacity()
                    .checked_mul(size_of::<Disposition>())
                    .and_then(|qualifications| bytes.checked_add(qualifications))
            })
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .map(JobBytes::new)
            .ok_or(JobError::Limit("native result size"))
    }
}

pub enum NativeJobResult {
    Audio(NativeAudioResult),
    WaveConversion(conversion::ConvertedWave),
    PatternAnalysis(pattern_jobs::PatternAudioJobResult),
    PatternSvg(pattern_jobs::PatternSvgJobResult),
}

impl JobMaterial for NativeJobResult {
    fn retained_bytes(&self) -> std::result::Result<JobBytes, JobError> {
        let payload = match self {
            Self::Audio(result) => result.retained_bytes()?,
            Self::WaveConversion(result) => result.retained_bytes()?,
            Self::PatternAnalysis(result) => result.retained_bytes()?,
            Self::PatternSvg(result) => result.retained_bytes()?,
        };
        size_of::<Self>()
            .checked_add(payload.get())
            .map(JobBytes::new)
            .ok_or(JobError::Limit("native job result bytes"))
    }
}
