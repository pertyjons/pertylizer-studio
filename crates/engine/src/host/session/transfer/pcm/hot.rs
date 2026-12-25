//! Fixed-size binding checks and interruption; no source/capture storage is released.
use super::SessionAudio;
use crate::recording::pcm::SessionBinding;
impl SessionAudio {
    pub(in crate::host) fn pcm_binding(&self) -> SessionBinding {
        SessionBinding {
            family: self.family,
            generation: self.origin.generation,
            epoch: self.origin.epoch,
            plan: self.origin.plan,
            table: self.origin.table,
        }
    }
    pub(in crate::host) fn interrupt_pcm(&mut self, reason: crate::recording::pcm::PcmFaultReason) {
        if let Some(capture) = self.pcm.as_mut() {
            capture.interrupt(self.renderer.clock(), reason);
        }
    }
}
