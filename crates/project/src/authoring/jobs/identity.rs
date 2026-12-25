//! Job quantities, identities and captured inputs.
use super::*;

macro_rules! count {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name(usize);
        impl $name {
            pub const fn new(value: usize) -> Self {
                Self(value)
            }
            pub const fn get(self) -> usize {
                self.0
            }
        }
    };
}
count!(JobBytes);
count!(JobCount);
count!(WorkCount);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct JobRegistryInstanceId(pub(super) [u8; 16]);
impl JobRegistryInstanceId {
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}
macro_rules! ordinal {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name(pub(super) u64);
        impl $name {
            pub const fn as_u64(self) -> u64 {
                self.0
            }
            pub(super) fn next(self) -> Option<Self> {
                self.0.checked_add(1).map(Self)
            }
        }
    };
}
ordinal!(JobOrdinal);
ordinal!(ResolutionOrdinal);
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct JobId {
    pub(super) registry: JobRegistryInstanceId,
    pub(super) ordinal: JobOrdinal,
}
impl JobId {
    pub const fn ordinal(self) -> JobOrdinal {
        self.ordinal
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct LegacyCaptureId(pub(super) JobId);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputIdentity {
    Canonical(ProjectRevision),
    Legacy(LegacyCaptureId),
}
pub enum JobCapture<L> {
    Canonical(ProjectSnapshot),
    Legacy(L),
}
/// Trusted host implementation: include all retained variable-sized payloads.
pub trait JobMaterial: Send + Sync + 'static {
    fn retained_bytes(&self) -> Result<JobBytes, JobError>;
}
impl JobMaterial for () {
    fn retained_bytes(&self) -> Result<JobBytes, JobError> {
        Ok(JobBytes::new(0))
    }
}
#[derive(Debug, Clone, Copy)]
pub struct JobLimits {
    pub records: JobCount,
    pub queued: JobCount,
    pub workers: JobCount,
    pub captured_bytes: JobBytes,
    pub result_bytes: JobBytes,
    pub items_per_job: WorkCount,
    pub frames_per_job: WorkCount,
    pub artifacts_per_job: JobCount,
    pub path_bytes: JobBytes,
}
#[derive(Debug, Clone)]
pub struct JobRequest<O> {
    pub options: O,
    pub result_reservation: JobBytes,
    pub items: WorkCount,
    pub frames: WorkCount,
    pub outputs: Vec<PathBuf>,
}
