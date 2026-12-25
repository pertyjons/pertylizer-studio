pub mod atomic;
pub(crate) mod native_project;
pub(crate) mod native_recovery_root;
// Linux recovery is opt-in. The ordinary constructor keeps cache I/O disabled.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) mod native_recovery;
