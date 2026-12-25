//! Open-instance and revision identity with exact encoding.
use super::*;

/// One open lifetime in an Application registry. Parsing claims no authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct OpenInstanceId(pub(super) [u8; 16]);
impl OpenInstanceId {
    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }
}
impl fmt::Display for OpenInstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}
impl FromStr for OpenInstanceId {
    type Err = RevisionEncodingError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        fn nibble(byte: u8) -> Result<u8, RevisionEncodingError> {
            match byte {
                b'0'..=b'9' => Ok(byte - b'0'),
                b'a'..=b'f' => Ok(byte - b'a' + 10),
                _ => Err(RevisionEncodingError::Instance),
            }
        }
        if value.len() != 32 {
            return Err(RevisionEncodingError::Instance);
        }
        let mut bytes = [0; 16];
        for (pair, destination) in value.as_bytes().as_chunks::<2>().0.iter().zip(&mut bytes) {
            *destination = nibble(pair[0])? * 16 + nibble(pair[1])?;
        }
        Ok(Self(bytes))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct RevisionOrdinal(pub(super) u64);
impl RevisionOrdinal {
    pub const ZERO: Self = Self(0);
    pub const fn as_u64(self) -> u64 {
        self.0
    }
    pub(super) fn checked_next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}
impl FromStr for RevisionOrdinal {
    type Err = RevisionEncodingError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty()
            || value.len() > 20
            || !value.bytes().all(|b| b.is_ascii_digit())
            || (value.len() > 1 && value.starts_with('0'))
        {
            return Err(RevisionEncodingError::Ordinal);
        }
        value
            .parse::<u64>()
            .map(Self)
            .map_err(|_| RevisionEncodingError::Ordinal)
    }
}

/// A snapshot's instance-qualified name. It is not a mutation capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ProjectRevision {
    pub(super) instance: OpenInstanceId,
    pub(super) ordinal: RevisionOrdinal,
}
impl ProjectRevision {
    pub const fn instance(self) -> OpenInstanceId {
        self.instance
    }
    pub const fn ordinal(self) -> RevisionOrdinal {
        self.ordinal
    }
    /// Rebuild an observed label from an ordinal captured in this same lifetime.
    /// This creates no snapshot or mutation authority.
    pub(in super::super) const fn with_ordinal(self, ordinal: RevisionOrdinal) -> Self {
        Self {
            instance: self.instance,
            ordinal,
        }
    }
    pub const fn expected(self) -> ExpectedRevision {
        ExpectedRevision(self)
    }
}
impl fmt::Display for ProjectRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.instance, self.ordinal.0)
    }
}

/// Untrusted request precondition; only the mutable owner can compare/publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ExpectedRevision(pub(super) ProjectRevision);
impl ExpectedRevision {
    pub const fn instance(self) -> OpenInstanceId {
        self.0.instance
    }
    pub const fn ordinal(self) -> RevisionOrdinal {
        self.0.ordinal
    }
}
impl fmt::Display for ExpectedRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl FromStr for ExpectedRevision {
    type Err = RevisionEncodingError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (instance, ordinal) = value
            .split_once(':')
            .ok_or(RevisionEncodingError::Separator)?;
        Ok(Self(ProjectRevision {
            instance: instance.parse()?,
            ordinal: ordinal.parse()?,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RevisionEncodingError {
    #[error("an open instance token must contain exactly 32 lowercase hexadecimal digits")]
    Instance,
    #[error("a revision ordinal must be a canonical unsigned decimal u64")]
    Ordinal,
    #[error("an expected revision must have instance:ordinal form")]
    Separator,
}

crate::snapshot_storage::scalar!(ProjectRevision);
