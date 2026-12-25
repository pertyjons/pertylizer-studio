//! Test-only FTZ/DAZ guard verifying arithmetic-environment refusals (ADR-0104 clause 8).
#![allow(
    unsafe_code,
    reason = "ADR-0104 clause 8: test-only FTZ/DAZ guard verifying arithmetic-environment refusal"
)]

#[must_use]
pub struct DenormalGuard {
    #[cfg(target_arch = "x86_64")]
    previous_mxcsr: u32,
    #[cfg(target_arch = "aarch64")]
    previous_fpcr: u64,
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    _phantom: (),
}

impl DenormalGuard {
    #[inline]
    pub fn new() -> Self {
        core::cfg_select! {
            target_arch = "x86_64" => {
                let mut previous: u32 = 0;
                // Safety: reading/writing thread-local MXCSR; RAII restores on drop.
                unsafe { core::arch::asm!("stmxcsr [{}]", in(reg) &mut previous, options(nostack)) };
                let new_val = previous | (1 << 15) | (1 << 6);
                unsafe {
                    core::arch::asm!("ldmxcsr [{}]", in(reg) &new_val, options(nostack, readonly))
                };
                Self { previous_mxcsr: previous }
            }
            target_arch = "aarch64" => {
                let previous: u64;
                // Safety: reading/writing thread-local FPCR; RAII restores on drop.
                unsafe { core::arch::asm!("mrs {}, fpcr", out(reg) previous) };
                unsafe { core::arch::asm!("msr fpcr, {}", in(reg) previous | (1 << 24)) };
                Self { previous_fpcr: previous }
            }
            _ => {
                Self { _phantom: () }
            }
        }
    }
}

impl Default for DenormalGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DenormalGuard {
    #[inline]
    fn drop(&mut self) {
        core::cfg_select! {
            target_arch = "x86_64" => {
                unsafe {
                    core::arch::asm!("ldmxcsr [{}]", in(reg) &self.previous_mxcsr, options(nostack, readonly))
                };
            }
            target_arch = "aarch64" => {
                unsafe { core::arch::asm!("msr fpcr, {}", in(reg) self.previous_fpcr) };
            }
            _ => {}
        }
    }
}
