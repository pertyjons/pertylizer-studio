//! What an export produces.
use super::*;

pub struct NativeAudioResult {
    pub revision: ProjectRevision,
    pub shape: PcmShape,
    pub qualifications: Vec<Disposition>,
    pub artifact: wav::WavArtifact,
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
        self.qualifications
            .capacity()
            .checked_mul(size_of::<Disposition>())
            .and_then(|bytes| bytes.checked_add(size_of::<Self>()))
            .map(JobBytes::new)
            .ok_or(JobError::Limit("native result size"))
    }
}
