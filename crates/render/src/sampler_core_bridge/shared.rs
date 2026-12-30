//! Shares prepared audio between the plans that play it at the same time.
//!
//! An edit compiles a new plan while the old one plays. Without this, every edit would
//! prepare all samples again and hold them twice.
use super::bank::BankPcmKey;
use perty_engine::sample::{PreparedSample, WeakSample};
use std::sync::{Mutex, MutexGuard, PoisonError};

static SHARED: Mutex<Vec<(BankPcmKey, WeakSample)>> = Mutex::new(Vec::new());

/// A list that a panic left behind is still a list of valid entries.
fn shared() -> MutexGuard<'static, Vec<(BankPcmKey, WeakSample)>> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets go of audio that nothing plays any more. Its memory is held until then.
pub(super) fn forget_unused() {
    shared().retain(|(_, sample)| sample.upgrade().is_some());
}

pub(super) fn find(key: BankPcmKey) -> Option<PreparedSample> {
    (shared().iter())
        .filter(|(held, _)| *held == key)
        .find_map(|(_, sample)| sample.upgrade())
}

pub(super) fn keep(key: BankPcmKey, sample: &PreparedSample) {
    shared().push((key, sample.downgrade()));
}
