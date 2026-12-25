//! Asset digests, sizes and encodings.
use super::*;

/// Exact canonical payload length, distinct from a requested allocation quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct AssetPayloadBytes(pub(super) u64);
impl AssetPayloadBytes {
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Digest identity of exact uncompressed canonical bytes, not an entity ordinal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[must_use]
pub struct AssetId(pub(super) [u8; 32]);

impl AssetId {
    pub(super) fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("sha256:")?;
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for AssetId {
    type Err = AssetError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let text = value.strip_prefix("sha256:").ok_or(AssetError::InvalidId)?;
        if text.len() != 64 {
            return Err(AssetError::InvalidId);
        }
        let nibble = |byte| match byte {
            b'0'..=b'9' => Ok(byte - b'0'),
            b'a'..=b'f' => Ok(byte - b'a' + 10),
            _ => Err(AssetError::InvalidId),
        };
        let mut digest = [0; 32];
        for (pair, destination) in text.as_bytes().as_chunks::<2>().0.iter().zip(&mut digest) {
            *destination = nibble(pair[0])? * 16 + nibble(pair[1])?;
        }
        Ok(Self(digest))
    }
}

impl Serialize for AssetId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for AssetId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssetEncoding {
    #[serde(rename = "pcm-f32le-v1")]
    PcmF32LeV1,
    #[serde(rename = "source-bytes-v1")]
    SourceBytesV1,
}
