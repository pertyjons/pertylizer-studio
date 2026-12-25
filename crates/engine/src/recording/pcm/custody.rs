//! Shared cold admission and lifetime charges for every prepared session take.
//! No method or destructor here may run on a callback. Hot code only borrows
//! the capture and never releases its entitlement.
use super::{
    PcmCaptureError, PcmCaptureRequest, PcmProjectionInput, PcmStorage, PreparedPcmCapture,
    SessionBinding,
};
use crate::{
    profile::RecordingLimits,
    quantities::{CaptureResultCount, PreparedBytes},
    recording::CaptureError,
};
use std::sync::{Arc, Mutex};

/// Aggregate cold totals, including the shared state and configured inline rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcmCustodyUsage {
    pub retained: CaptureResultCount,
    pub bytes: PreparedBytes,
    pub limit: Option<PreparedBytes>,
}
struct State {
    configured: Option<RecordingLimits>,
    retained: CaptureResultCount,
    bytes: PreparedBytes,
    baseline: PreparedBytes,
    fault: bool,
}
pub(crate) struct PcmCustody {
    state: Mutex<State>,
}

impl PcmCustody {
    pub(super) fn body_backing_bound() -> Result<PreparedBytes, PcmCaptureError> {
        let layout = std::alloc::Layout::new::<[std::sync::atomic::AtomicUsize; 2]>()
            .extend(std::alloc::Layout::new::<Self>())
            .map_err(|_| CaptureError::LayoutOverflow)?
            .0
            .pad_to_align();
        Ok(PreparedBytes::measured(
            u64::try_from(layout.size()).map_err(|_| CaptureError::LayoutOverflow)?,
        ))
    }
    pub(super) fn metadata_bytes(
        limits: RecordingLimits,
    ) -> Result<PreparedBytes, PcmCaptureError> {
        // Requested state, two shared-ownership words and all inline result rows.
        // This conservative charge is not an allocator/RSS peak measurement.
        let slots = limits
            .capture()
            .ok_or(CaptureError::MissingConfiguration)?
            .max_pending_capture_results();
        let inline_rows = u64::from(slots.get())
            .checked_mul(
                u64::try_from(size_of::<PreparedPcmCapture>())
                    .map_err(|_| CaptureError::LayoutOverflow)?,
            )
            .ok_or(CaptureError::LayoutOverflow)?;
        let state = Self::body_backing_bound()?.get();
        Ok(PreparedBytes::measured(
            state
                .checked_add(inline_rows)
                .ok_or(CaptureError::LayoutOverflow)?,
        ))
    }
    pub(crate) fn new(limits: RecordingLimits) -> Result<Arc<Self>, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        let bytes = Self::metadata_bytes(limits)?;
        if bytes > capture.max_capture_bytes() {
            return Err(CaptureError::ByteBudget {
                required: bytes,
                available: capture.max_capture_bytes(),
            }
            .into());
        }
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                configured: None,
                retained: CaptureResultCount::measured(0),
                bytes,
                baseline: bytes,
                fault: false,
            }),
        }))
    }
    pub(crate) fn usage(&self) -> Result<PcmCustodyUsage, PcmCaptureError> {
        let state = self.state.lock().map_err(|_| PcmCaptureError::Custody)?;
        if state.fault {
            return Err(PcmCaptureError::Custody);
        }
        Ok(PcmCustodyUsage {
            retained: state.retained,
            bytes: state.bytes,
            limit: state
                .configured
                .and_then(|limits| limits.capture().map(|capture| capture.max_capture_bytes())),
        })
    }
    pub(crate) fn prepare(
        self: &Arc<Self>,
        binding: SessionBinding,
        request: PcmCaptureRequest,
        original: &[f32],
        projection: Option<PcmProjectionInput>,
        limits: RecordingLimits,
    ) -> Result<PreparedPcmCapture, PcmCaptureError> {
        let capture = limits.capture().ok_or(CaptureError::MissingConfiguration)?;
        // Holding this cold lock through construction prevents another producer
        // from spending the same bytes or result entitlement in parallel.
        let mut state = self.state.lock().map_err(|_| PcmCaptureError::Custody)?;
        if state.fault {
            return Err(PcmCaptureError::Custody);
        }
        if state.configured.is_some_and(|current| current != limits) {
            return Err(PcmCaptureError::ConfigurationChanged);
        }
        if state.retained >= capture.max_pending_capture_results() {
            return Err(CaptureError::ResultsFull.into());
        }
        let limit = capture.max_capture_bytes();
        let baseline = if state.retained.get() == 0 {
            Self::metadata_bytes(limits)?
        } else {
            state.baseline
        };
        let occupied = if state.retained.get() == 0 {
            baseline
        } else {
            state.bytes
        };
        let available = limit
            .get()
            .checked_sub(occupied.get())
            .map(PreparedBytes::measured)
            .ok_or(CaptureError::ByteBudget {
                required: occupied,
                available: limit,
            })?;
        let storage =
            match PcmStorage::prepare(binding, request, original, projection, limits, available) {
                Ok(owner) => Box::new(owner),
                Err(PcmCaptureError::Storage(CaptureError::ByteBudget { required, .. })) => {
                    let required = required
                        .get()
                        .checked_add(occupied.get())
                        .map(PreparedBytes::measured)
                        .ok_or(CaptureError::LayoutOverflow)?;
                    return Err(CaptureError::ByteBudget {
                        required,
                        available: limit,
                    }
                    .into());
                }
                Err(error) => return Err(error),
            };
        let bytes = storage.bytes_reserved();
        let total = occupied
            .get()
            .checked_add(bytes.get())
            .map(PreparedBytes::measured)
            .filter(|total| *total <= limit)
            .ok_or(CaptureError::LayoutOverflow)?;
        let retained = state
            .retained
            .get()
            .checked_add(1)
            .map(CaptureResultCount::measured)
            .ok_or(CaptureError::LayoutOverflow)?;
        let entitlement = PcmEntitlement {
            custody: Arc::clone(self),
            bytes,
        };
        state.bytes = total;
        state.retained = retained;
        state.baseline = baseline;
        state.configured = Some(limits);
        Ok(PreparedPcmCapture {
            storage,
            entitlement,
        })
    }
}

pub(super) struct PcmEntitlement {
    custody: Arc<PcmCustody>,
    bytes: PreparedBytes,
}
impl PcmEntitlement {
    pub(super) const fn bytes_reserved(&self) -> PreparedBytes {
        self.bytes
    }
}
impl Drop for PcmEntitlement {
    fn drop(&mut self) {
        let mut state = match self.custody.state.lock() {
            Ok(state) => state,
            Err(poisoned) => {
                // Destruction cannot return an error. Preserve a sticky refusal for
                // subsequent usage/admission instead of silently repairing accounting.
                poisoned.into_inner().fault = true;
                return;
            }
        };
        if state.fault {
            return;
        }
        let Some(bytes) = state
            .bytes
            .get()
            .checked_sub(self.bytes.get())
            .map(PreparedBytes::measured)
            .filter(|bytes| *bytes >= state.baseline)
        else {
            state.fault = true;
            return;
        };
        let Some(retained) = state
            .retained
            .get()
            .checked_sub(1)
            .map(CaptureResultCount::measured)
        else {
            state.fault = true;
            return;
        };
        state.bytes = bytes;
        state.retained = retained;
        if retained.get() == 0 {
            state.configured = None;
        }
    }
}

#[cfg(test)]
mod storage_tests;
