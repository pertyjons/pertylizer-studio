//! Exact finite software PCM retained by the owning session.
//! Nominal input quanta authorize publication; output delivery does not. This
//! owner provides no hardware-clock or canonical musical-map authority.
mod custody;
mod hot;
mod projection;
mod source;
mod storage;
pub(crate) use custody::PcmCustody;
pub use custody::PcmCustodyUsage;
pub use projection::{PcmEndpoint, PcmProjectionInput, PcmProjectionView};
pub use storage::{PcmCaptureStorageQuote, PcmProjectionStorageInput};
#[cfg(test)]
pub(crate) mod tests;
use crate::{
    host::{
        ConnectionGeneration, OutputFormat, audio_input::InputFrame, session::SessionCommandId,
    },
    identity::TableId,
    plan::PlanId,
    profile::RecordingLimits,
    quantities::{PreparedBytes, RecordCount},
    recording::{CaptureError, CaptureWindow},
    time::{FrameCount, QUANTUM_FRAMES, SampleTime, StreamAnchor, StreamEpoch},
};
use source::SoftwareSource;
use thiserror::Error;

/// Supported-build backing for one shared custody body, without any take's PCM,
/// projection or descriptor buffers. Price each independently retained logical
/// view explicitly; cloning its Arc need not allocate another physical body.
pub fn custody_backing_bound() -> Result<PreparedBytes, PcmCaptureError> {
    PcmCustody::body_backing_bound()
}

/// A non-reused opened session's seal; authorized successor preparation retains it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(crate) struct SessionFamily(ConnectionGeneration);
impl SessionFamily {
    pub(crate) const fn opened(generation: ConnectionGeneration) -> Self {
        Self(generation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SessionBinding {
    pub(crate) family: SessionFamily,
    pub(crate) generation: ConnectionGeneration,
    pub(crate) epoch: StreamEpoch,
    pub(crate) plan: PlanId,
    pub(crate) table: TableId,
}

/// Cold source schedule and selected nominal input interval. The session supplies
/// its private binding; the actual Playing anchor must match every selected quantum.
#[derive(Debug, Clone, Copy)]
pub struct PcmCaptureRequest {
    pub format: OutputFormat,
    pub source_first: InputFrame,
    pub source_at: SampleTime,
    pub start: SampleTime,
    pub end: SampleTime,
    pub anchor: StreamAnchor,
    pub descriptors: RecordCount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcmFaultReason {
    Binding,
    Transport,
    SourceGap,
    SourceShape,
    DescriptorBudget,
    Range,
    Render,
    Closed,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmFault {
    pub at: SampleTime,
    pub reason: PcmFaultReason,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PcmCaptureStatus {
    Armed,
    Capturing,
    Complete,
    Interrupted(PcmFault),
}

/// Published original-source attribution; fields cannot be caller-stamped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmDescriptor {
    generation: ConnectionGeneration,
    first: InputFrame,
    nominal: SampleTime,
    frames: FrameCount,
    epoch: StreamEpoch,
    format: OutputFormat,
}
impl PcmDescriptor {
    pub const fn generation(self) -> ConnectionGeneration {
        self.generation
    }
    pub const fn first(self) -> InputFrame {
        self.first
    }
    pub const fn nominal(self) -> SampleTime {
        self.nominal
    }
    pub const fn frames(self) -> FrameCount {
        self.frames
    }
    pub const fn epoch(self) -> StreamEpoch {
        self.epoch
    }
    pub const fn format(self) -> OutputFormat {
        self.format
    }
}

#[derive(Debug, PartialEq, Error)]
pub enum PcmCaptureError {
    #[error(transparent)]
    Storage(#[from] CaptureError),
    #[error("source PCM is empty, non-finite or has invalid channel geometry")]
    SourceShape,
    #[error("software source rate differs from the actual session rate")]
    Rate,
    #[error("source or capture interval cannot be represented")]
    Range,
    #[error("source or selected frames exceed the recording limit")]
    FrameBudget,
    #[error("descriptor reservation cannot cover the selected quanta")]
    DescriptorBudget,
    #[error("source identity exhausted")]
    IdentityExhausted,
    #[error("capture belongs to a different session family")]
    Foreign,
    #[error("capture binding is no longer the installed session")]
    Binding,
    #[error("session already retains a PCM capture")]
    Retained,
    #[error("source start is behind the actual session clock")]
    MissedStart,
    #[error("session is unavailable for capture")]
    Closed,
    #[error("recording configuration cannot change while the session retains PCM owners")]
    ConfigurationChanged,
    #[error("PCM custody accounting is unavailable or inconsistent")]
    Custody,
    #[error("capture has no retained musical projection")]
    MissingProjection,
    #[error("retained tempo rate differs from the original source rate")]
    ProjectionRate,
    #[error(transparent)]
    Projection(crate::recording::projection::FrameProjectionError),
    #[error("capture is not Complete")]
    Incomplete,
    #[error("retained descriptor chain is invalid")]
    Chain,
}
impl From<crate::recording::projection::FrameProjectionError> for PcmCaptureError {
    fn from(error: crate::recording::projection::FrameProjectionError) -> Self {
        match error {
            crate::recording::projection::FrameProjectionError::Storage(error) => {
                Self::Storage(error)
            }
            error => Self::Projection(error),
        }
    }
}

/// Non-cloneable owner of both the separately charged source and capture slab.
/// All construction, removal and destruction are cold. Rendering only borrows it.
#[must_use]
struct PcmStorage {
    binding: SessionBinding,
    window: CaptureWindow,
    anchor: StreamAnchor,
    source: SoftwareSource,
    slab: Box<[f32]>,
    descriptors: Box<[Option<PcmDescriptor>]>,
    published: usize,
    samples: usize,
    pending: Option<PcmDescriptor>,
    transition: Option<SessionCommandId>,
    status: PcmCaptureStatus,
    bytes: PreparedBytes,
    projection: Option<Box<projection::PcmProjection>>,
}

impl PcmStorage {
    pub(crate) fn prepare(
        binding: SessionBinding,
        request: PcmCaptureRequest,
        original: &[f32],
        projection: Option<PcmProjectionInput>,
        limits: RecordingLimits,
        available: PreparedBytes,
    ) -> Result<Self, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        let layout = storage::PcmRequestLayout::for_request(request, limits)?;
        let window = CaptureWindow::new(binding.epoch, request.start, request.end)?;
        let length = layout.samples;
        let count = layout.descriptors;
        let fixed = u64::try_from(size_of::<Self>()).map_err(|_| CaptureError::LayoutOverflow)?;
        let descriptor_bytes = layout.descriptor_bytes.get();
        let raw_without_source = layout.raw_without_source.get();
        let limit = available;
        let projection = projection
            .map(|input| {
                projection::PcmProjection::prepare(
                    input,
                    request,
                    capture.max_projection_ticks(),
                    PreparedBytes::measured(add_bytes(
                        raw_without_source,
                        array_bytes::<f32>(original.len())?,
                    )?),
                    limit,
                )
                .map(Box::new)
            })
            .transpose()?;
        let projection_bytes = projection
            .as_ref()
            .map_or(PreparedBytes::NONE, |projection| projection.bytes());
        let occupied =
            PreparedBytes::measured(add_bytes(raw_without_source, projection_bytes.get())?);
        check_allocation::<f32>(original.len(), occupied, limit)?;
        let source = SoftwareSource::prepare(
            binding,
            request,
            original,
            capture.max_audio_capture_frames(),
            occupied,
            limit,
        )?;
        if request.end > source.end() {
            return Err(PcmCaptureError::Range);
        }
        let source_bytes = source.bytes()?;
        let mut descriptors = Vec::new();
        let non_descriptors = PreparedBytes::measured(add_bytes(
            add_bytes(fixed, projection_bytes.get())?,
            add_bytes(source_bytes, array_bytes::<f32>(length)?)?,
        )?);
        check_allocation::<Option<PcmDescriptor>>(count, non_descriptors, limit)?;
        descriptors
            .try_reserve_exact(count)
            .map_err(|_| CaptureError::Allocation)?;
        check_allocation::<Option<PcmDescriptor>>(descriptors.capacity(), non_descriptors, limit)?;
        descriptors.resize(count, None);
        let descriptors = descriptors.into_boxed_slice();
        let non_slab = PreparedBytes::measured(add_bytes(
            add_bytes(fixed, projection_bytes.get())?,
            add_bytes(source_bytes, descriptor_bytes)?,
        )?);
        let mut slab = Vec::new();
        check_allocation::<f32>(length, non_slab, limit)?;
        slab.try_reserve_exact(length)
            .map_err(|_| CaptureError::Allocation)?;
        check_allocation::<f32>(slab.capacity(), non_slab, limit)?;
        slab.resize(length, 0.0);
        let bytes =
            PreparedBytes::measured(add_bytes(non_slab.get(), array_bytes::<f32>(length)?)?);
        Ok(Self {
            binding,
            window,
            anchor: request.anchor,
            source,
            slab: slab.into_boxed_slice(),
            descriptors,
            published: 0,
            samples: 0,
            pending: None,
            transition: None,
            status: PcmCaptureStatus::Armed,
            bytes,
            projection,
        })
    }
    pub const fn status(&self) -> PcmCaptureStatus {
        self.status
    }
    pub const fn window(&self) -> CaptureWindow {
        self.window
    }
    pub const fn bytes_reserved(&self) -> PreparedBytes {
        self.bytes
    }
    pub fn format(&self) -> OutputFormat {
        self.source.format()
    }
    pub const fn plan_id(&self) -> PlanId {
        self.binding.plan
    }
    pub fn qualified_samples(&self) -> &[f32] {
        self.slab.get(..self.samples).unwrap_or(&[])
    }
    pub fn descriptors(&self) -> impl Iterator<Item = PcmDescriptor> + '_ {
        self.descriptors
            .iter()
            .take(self.published)
            .flatten()
            .copied()
    }
    /// Failed-quantum bytes remain attributed but cannot be finalized automatically.
    pub fn tentative(&self) -> Option<(PcmDescriptor, &[f32])> {
        let descriptor = self.pending?;
        let n = usize::try_from(descriptor.frames.as_u64())
            .ok()?
            .checked_mul(descriptor.format.layout.channels())?;
        Some((
            descriptor,
            self.slab.get(self.samples..self.samples.checked_add(n)?)?,
        ))
    }
    /// Cold complete-chain validation before any later separately charged PCM copy.
    /// This proves source frames only; a canonical host must prove its musical map.
    pub fn validate_complete(&self) -> Result<(), PcmCaptureError> {
        if self.status != PcmCaptureStatus::Complete || self.pending.is_some() {
            return Err(PcmCaptureError::Incomplete);
        }
        let mut at = self.window.start();
        let mut first = self.source.frame_at(at).ok_or(PcmCaptureError::Chain)?;
        let mut samples = 0_usize;
        for descriptor in self.descriptors() {
            if descriptor.frames == FrameCount::ZERO
                || descriptor.generation != self.source.generation()
                || descriptor.format != self.source.format()
                || descriptor.epoch != self.window.epoch()
                || descriptor.nominal != at
                || descriptor.first != first
            {
                return Err(PcmCaptureError::Chain);
            }
            at = at
                .checked_add(descriptor.frames)
                .map_err(|_| PcmCaptureError::Chain)?;
            first = InputFrame::new(
                first
                    .as_u64()
                    .checked_add(descriptor.frames.as_u64())
                    .ok_or(PcmCaptureError::Chain)?,
            );
            let n = usize::try_from(descriptor.frames.as_u64())
                .ok()
                .and_then(|n| n.checked_mul(descriptor.format.layout.channels()))
                .ok_or(PcmCaptureError::Chain)?;
            samples = samples.checked_add(n).ok_or(PcmCaptureError::Chain)?;
        }
        if at != self.window.end()
            || samples != self.slab.len()
            || samples != self.samples
            || self.qualified_samples().iter().any(|v| !v.is_finite())
        {
            return Err(PcmCaptureError::Chain);
        }
        Ok(())
    }
    pub(crate) const fn binding(&self) -> SessionBinding {
        self.binding
    }
    pub(crate) fn source_start(&self) -> SampleTime {
        self.source.start()
    }
}
fn add_bytes(a: u64, b: u64) -> Result<u64, CaptureError> {
    a.checked_add(b).ok_or(CaptureError::LayoutOverflow)
}
fn array_bytes<T>(count: usize) -> Result<u64, CaptureError> {
    count
        .checked_mul(size_of::<T>())
        .filter(|n| *n <= isize::MAX as usize)
        .and_then(|n| u64::try_from(n).ok())
        .ok_or(CaptureError::LayoutOverflow)
}
fn check_allocation<T>(
    count: usize,
    occupied: PreparedBytes,
    limit: PreparedBytes,
) -> Result<(), CaptureError> {
    let required = PreparedBytes::measured(add_bytes(occupied.get(), array_bytes::<T>(count)?)?);
    if required > limit {
        return Err(CaptureError::ByteBudget {
            required,
            available: limit,
        });
    }
    Ok(())
}

/// An inline capability over all component-owned capture storage. Caller-owned
/// queues/slots carry this value. The storage Box is destroyed before the loan;
/// no charge is returned while its source, slab, descriptors or header still live.
#[must_use]
pub struct PreparedPcmCapture {
    storage: Box<PcmStorage>,
    entitlement: custody::PcmEntitlement,
}
impl PreparedPcmCapture {
    /// Cold mathematical view of the immutable pre-capture map. A host still
    /// has to establish canonical compile/activation provenance before insertion.
    pub fn projection(&self) -> Result<PcmProjectionView<'_>, PcmCaptureError> {
        self.validate_complete()?;
        let projection = self
            .storage
            .projection
            .as_deref()
            .ok_or(PcmCaptureError::MissingProjection)?;
        Ok(PcmProjectionView::new(self, projection))
    }
    pub fn status(&self) -> PcmCaptureStatus {
        self.storage.status()
    }
    pub fn window(&self) -> CaptureWindow {
        self.storage.window()
    }
    pub fn bytes_reserved(&self) -> PreparedBytes {
        self.entitlement.bytes_reserved()
    }
    pub fn format(&self) -> OutputFormat {
        self.storage.format()
    }
    pub fn plan_id(&self) -> PlanId {
        self.storage.plan_id()
    }
    /// Identity of the actual finite software source, available before its first
    /// published descriptor. This is distinct from a session, plan or host row.
    /// It survives interruption and cold removal with the original raw owner.
    pub fn source_generation(&self) -> crate::host::ConnectionGeneration {
        self.storage.source.generation()
    }
    pub fn qualified_samples(&self) -> &[f32] {
        self.storage.qualified_samples()
    }
    pub fn descriptors(&self) -> impl Iterator<Item = PcmDescriptor> + '_ {
        self.storage.descriptors()
    }
    pub fn tentative(&self) -> Option<(PcmDescriptor, &[f32])> {
        self.storage.tentative()
    }
    pub fn validate_complete(&self) -> Result<(), PcmCaptureError> {
        self.storage.validate_complete()
    }
    pub(crate) fn binding(&self) -> SessionBinding {
        self.storage.binding()
    }
    pub(crate) fn source_start(&self) -> SampleTime {
        self.storage.source_start()
    }
}
