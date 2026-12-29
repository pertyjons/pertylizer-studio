//! Byte quantity used by the native storage quotes.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct RuntimeBytes(u64);
impl RuntimeBytes {
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}
