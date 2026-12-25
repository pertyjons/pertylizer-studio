//! Pure supported-build storage prices. These are no source or mapping authority.
use super::*;
use crate::{
    tempo::{TempoMap, projection::ProjectionInterval},
    time::PlanPosition,
};

#[derive(Clone, Copy)]
#[must_use]
pub struct PcmProjectionStorageInput<'a> {
    tempo: &'a TempoMap,
    interval: ProjectionInterval,
}
impl<'a> PcmProjectionStorageInput<'a> {
    pub const fn new(tempo: &'a TempoMap, interval: ProjectionInterval) -> Self {
        Self { tempo, interval }
    }
}

pub(super) struct PcmRequestLayout {
    pub(super) samples: usize,
    pub(super) descriptors: usize,
    pub(super) raw_without_source: PreparedBytes,
    pub(super) descriptor_bytes: PreparedBytes,
}
impl PcmRequestLayout {
    pub(super) fn for_request(
        request: PcmCaptureRequest,
        limits: RecordingLimits,
    ) -> Result<Self, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        if request.start >= request.end || request.source_at > request.start {
            return Err(PcmCaptureError::Range);
        }
        for at in [request.start, request.end] {
            let distance = at
                .as_u64()
                .checked_sub(request.anchor.time().as_u64())
                .ok_or(PcmCaptureError::Range)?;
            let position = request
                .anchor
                .position()
                .checked_add(FrameCount::new(distance))
                .map_err(|_| PcmCaptureError::Range)?;
            if request.anchor.time_of(position) != Some(at) {
                return Err(PcmCaptureError::Range);
            }
        }
        let selected = request.end.as_u64() - request.start.as_u64();
        if selected > capture.max_audio_capture_frames().as_u64() {
            return Err(PcmCaptureError::FrameBudget);
        }
        let descriptors =
            usize::try_from(request.descriptors.get()).map_err(|_| CaptureError::LayoutOverflow)?;
        let quanta = (request.end.as_u64() - 1) / u64::from(QUANTUM_FRAMES)
            - request.start.as_u64() / u64::from(QUANTUM_FRAMES)
            + 1;
        if u64::from(request.descriptors.get()) < quanta {
            return Err(PcmCaptureError::DescriptorBudget);
        }
        let samples = usize::try_from(selected)
            .ok()
            .and_then(|n| n.checked_mul(request.format.layout.channels()))
            .ok_or(CaptureError::LayoutOverflow)?;
        let fixed =
            u64::try_from(size_of::<PcmStorage>()).map_err(|_| CaptureError::LayoutOverflow)?;
        let descriptor_bytes = array_bytes::<Option<PcmDescriptor>>(descriptors)?;
        let raw_without_source = add_bytes(
            fixed,
            add_bytes(descriptor_bytes, array_bytes::<f32>(samples)?)?,
        )?;
        Ok(Self {
            samples,
            descriptors,
            raw_without_source: PreparedBytes::measured(raw_without_source),
            descriptor_bytes: PreparedBytes::measured(descriptor_bytes),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmCaptureStorageQuote {
    construction: PreparedBytes,
    retained: PreparedBytes,
    payload: PreparedBytes,
    baseline: PreparedBytes,
}
impl PcmCaptureStorageQuote {
    /// Price before copying original PCM or tempo. Checks only range/layout and
    /// configured individual/fresh-minimum budgets. Actual values, live aggregate
    /// custody, source binding, endpoint mapping and attachment still may refuse.
    pub fn for_frames(
        request: PcmCaptureRequest,
        original_frames: FrameCount,
        projection: Option<PcmProjectionStorageInput<'_>>,
        limits: RecordingLimits,
    ) -> Result<Self, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        let layout = PcmRequestLayout::for_request(request, limits)?;
        if original_frames == FrameCount::ZERO {
            return Err(PcmCaptureError::SourceShape);
        }
        let source_end = SoftwareSource::checked_end(
            request,
            original_frames,
            capture.max_audio_capture_frames(),
        )?;
        if request.end > source_end {
            return Err(PcmCaptureError::Range);
        }
        let source_samples = usize::try_from(original_frames.as_u64())
            .ok()
            .and_then(|frames| frames.checked_mul(request.format.layout.channels()))
            .ok_or(CaptureError::LayoutOverflow)?;
        let source = array_bytes::<f32>(source_samples)?;
        let mut arrays = add_bytes(
            source,
            add_bytes(
                layout.descriptor_bytes.get(),
                array_bytes::<f32>(layout.samples)?,
            )?,
        )?;
        let projected = if let Some(input) = projection {
            let (count, fixed) = projection::PcmProjection::layout(
                input.tempo,
                input.interval,
                request,
                capture.max_projection_ticks(),
            )?;
            let table = array_bytes::<PlanPosition>(count)?;
            // Copying a retained map is caller work, conservatively paid here
            // alongside its eventual owned view. It issues no map provenance.
            arrays = add_bytes(
                arrays,
                add_bytes(
                    table,
                    u64::try_from(input.tempo.bytes_held())
                        .map_err(|_| CaptureError::LayoutOverflow)?,
                )?,
            )?;
            add_bytes(fixed, table)?
        } else {
            0
        };
        let payload = PreparedBytes::measured(add_bytes(
            layout.raw_without_source.get(),
            add_bytes(source, projected)?,
        )?);
        let baseline = PcmCustody::metadata_bytes(limits)?;
        let minimum = PreparedBytes::measured(add_bytes(baseline.get(), payload.get())?);
        if minimum > capture.max_capture_bytes() {
            return Err(CaptureError::ByteBudget {
                required: minimum,
                available: capture.max_capture_bytes(),
            }
            .into());
        }
        let header = u64::try_from(size_of::<PreparedPcmCapture>())
            .map_err(|_| CaptureError::LayoutOverflow)?;
        let retained = PreparedBytes::measured(add_bytes(
            payload.get(),
            add_bytes(header, custody_backing_bound()?.get())?,
        )?);
        let construction = PreparedBytes::measured(add_bytes(retained.get(), arrays)?);
        Ok(Self {
            construction,
            retained,
            payload,
            baseline,
        })
    }
    /// Includes one conservative additional array/map population for preparation.
    /// Caller-owned source views and extra wrappers remain separate charges.
    pub const fn construction_backing_bound(self) -> PreparedBytes {
        self.construction
    }
    /// Actual take payload plus inline capability/entitlement and a full custody
    /// body view; sharing another owner's Arc never supplies its byte credit.
    pub const fn retained_backing_bound(self) -> PreparedBytes {
        self.retained
    }
    /// The constructor's requested per-take custody increment, without baseline.
    pub const fn payload_backing_bound(self) -> PreparedBytes {
        self.payload
    }
    /// Fixed actual custody/configured-row charge, independent of retained takes.
    pub const fn custody_baseline(self) -> PreparedBytes {
        self.baseline
    }
}

#[cfg(test)]
mod tests;
