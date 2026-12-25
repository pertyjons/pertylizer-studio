//! Allows one open device at a time.
use super::*;

// Serialize document replacement across workers. Callback tokens must disappear
// before another stream can start. Keep the reservation on uncertain shutdown.
pub(super) struct Lease {
    pub(super) token: Arc<()>,
    pub(super) frames: Arc<HeapRb<Frame>>,
    pub(super) faults: Arc<HeapRb<cpal::Error>>,
    pub(super) gate: Arc<Gate>,
}

impl Lease {
    pub(super) fn acquire(gate: Arc<Gate>) -> Result<Self, JobError> {
        // Nothing fallible may run between reserving BUSY and installing Drop.
        let token = Arc::new(());
        let frames = Arc::new(HeapRb::new(CAPACITY.as_usize().ok_or(JobError::State)?));
        let faults = Arc::new(HeapRb::new(usize::try_from(FAULTS.get()).map_err(error)?));
        let until = Instant::now() + Duration::from_millis(250);
        while BUSY
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            if let Some(reason) = shutdown_warning() {
                return Err(error(reason));
            }
            if Instant::now() >= until {
                return Err(error("Previous stream has not closed"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(Self {
            token,
            frames,
            faults,
            gate,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if Arc::strong_count(&self.token) == 1 && !self.gate.overflowed() {
            BUSY.store(false, Ordering::Release);
        } else {
            // Quarantine the backing and prevent further device opens. A late
            // callback must never become the last owner of a shared allocation.
            self.gate.fault();
            QUARANTINED.store(true, Ordering::Release);
            std::mem::forget((
                self.frames.clone(),
                self.faults.clone(),
                self.gate.clone(),
                self.token.clone(),
            ));
            eprintln!("{DISABLED}");
        }
    }
}
