//! Sample-count unit type.

use std::fmt;

/// A count of audio samples (`usize`).
///
/// Zero is ordinary (an empty buffer or zero-length span). Arithmetic is
/// explicitly checked or saturating so callers choose the overflow policy
/// rather than inheriting panicking or silently saturating operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct SampleCount(usize);

impl SampleCount {
    /// Zero samples.
    pub const ZERO: Self = Self(0);

    /// Construct a sample count.
    pub const fn new(count: usize) -> Self {
        Self(count)
    }

    /// Return the raw sample count.
    pub const fn as_usize(self) -> usize {
        self.0
    }

    /// Return `true` if this count is zero.
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Checked addition, returning `None` on overflow.
    #[must_use]
    pub const fn checked_add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(total) => Some(Self(total)),
            None => None,
        }
    }

    /// Checked subtraction, returning `None` on underflow.
    #[must_use]
    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {
        match self.0.checked_sub(rhs.0) {
            Some(diff) => Some(Self(diff)),
            None => None,
        }
    }

    /// Saturating addition, clamping at `usize::MAX`.
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    /// Saturating subtraction, clamping at `0`.
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }
}

impl From<usize> for SampleCount {
    fn from(count: usize) -> Self {
        Self(count)
    }
}

impl From<SampleCount> for usize {
    fn from(count: SampleCount) -> Self {
        count.0
    }
}

impl fmt::Display for SampleCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} samples", self.0)
    }
}
