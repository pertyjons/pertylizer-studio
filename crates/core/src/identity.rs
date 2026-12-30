//! The identity and the seed of a project.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// Text that is not an identity or a seed in the form that a project file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ProjectIdentityError {
    /// Not a namespace.
    #[error("a project namespace must contain exactly 32 lowercase hexadecimal digits")]
    Namespace,
    /// Not a seed.
    #[error("project seed must be a canonical decimal u64 string")]
    Seed,
}

/// The number that tells one project from another. Every value is valid, also zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct ProjectNamespace([u8; 16]);

impl ProjectNamespace {
    /// The namespace with these bytes, in the order of its text.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The bytes, in the order of its text.
    #[must_use]
    pub const fn as_bytes(self) -> [u8; 16] {
        self.0
    }

    /// The first and the last half as numbers.
    #[must_use]
    pub const fn as_words(self) -> [u64; 2] {
        let all = u128::from_be_bytes(self.0);
        [(all >> 64) as u64, all as u64]
    }
}

impl fmt::Display for ProjectNamespace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", u128::from_be_bytes(self.0))
    }
}

impl FromStr for ProjectNamespace {
    type Err = ProjectIdentityError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let lowercase = |byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        if text.len() != 32 || !text.bytes().all(lowercase) {
            return Err(ProjectIdentityError::Namespace);
        }
        u128::from_str_radix(text, 16)
            .map(|value| Self(value.to_be_bytes()))
            .map_err(|_| ProjectIdentityError::Namespace)
    }
}

/// The number that every random choice in a project starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ProjectSeed(u64);

impl ProjectSeed {
    /// The seed of a project that names none. Any number serves, because the identity of
    /// each note and node makes its draws differ.
    pub const DEFAULT: Self = Self(1);

    /// The seed with this number.
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// The number.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl fmt::Display for ProjectSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ProjectSeed {
    type Err = ProjectIdentityError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let canonical = text == "0" || !text.starts_with('0');
        if !canonical || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(ProjectIdentityError::Seed);
        }
        text.parse()
            .map(Self)
            .map_err(|_| ProjectIdentityError::Seed)
    }
}

macro_rules! saved_as_text {
    ($($Name:ident),+) => {$(
        impl Serialize for $Name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $Name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer)?
                    .parse()
                    .map_err(de::Error::custom)
            }
        }
    )+};
}
saved_as_text!(ProjectNamespace, ProjectSeed);
