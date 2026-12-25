//! PCM shape and header validation.
use super::*;

/// Positive source sample rate. The device unit is reused without its host
/// engine ceiling: canonical audio is not limited by one renderer's rate range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceSampleRate(DeviceSampleRate);

impl TryFrom<DeviceSampleRate> for SourceSampleRate {
    type Error = AssetError;
    fn try_from(value: DeviceSampleRate) -> Result<Self, Self::Error> {
        if value.as_u32() == 0 {
            return Err(AssetError::EmptyShape);
        }
        Ok(Self(value))
    }
}

impl SourceSampleRate {
    pub const fn as_device_rate(self) -> DeviceSampleRate {
        self.0
    }
}

/// Source channel count, not a hardware device's smaller channel representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceChannelCount(NonZeroU32);

impl TryFrom<u32> for SourceChannelCount {
    type Error = AssetError;
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        NonZeroU32::new(value)
            .map(Self)
            .ok_or(AssetError::EmptyShape)
    }
}

impl SourceChannelCount {
    pub const fn as_u32(self) -> u32 {
        self.0.get()
    }
}

/// Positive frames in canonical source audio, independent of address-space size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SourceFrameCount(NonZeroU64);

impl TryFrom<u64> for SourceFrameCount {
    type Error = AssetError;
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(AssetError::EmptyShape)
    }
}

impl SourceFrameCount {
    pub const fn as_u64(self) -> u64 {
        self.0.get()
    }
}

/// Positive typed PCM shape, checked against bytes when constructing an asset.
/// An asset's shape is derived from its header, never a second saved header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct PcmShape {
    pub(super) rate: SourceSampleRate,
    pub(super) channels: SourceChannelCount,
    pub(super) frames: SourceFrameCount,
}

impl PcmShape {
    pub const fn new(
        rate: SourceSampleRate,
        channels: SourceChannelCount,
        frames: SourceFrameCount,
    ) -> Self {
        Self {
            rate,
            channels,
            frames,
        }
    }
    pub const fn rate(self) -> SourceSampleRate {
        self.rate
    }
    pub const fn channels(self) -> SourceChannelCount {
        self.channels
    }
    pub const fn frames(self) -> SourceFrameCount {
        self.frames
    }

    pub(crate) fn byte_length(self) -> Result<u64, AssetError> {
        self.frames
            .as_u64()
            .checked_mul(u64::from(self.channels.as_u32()))
            .and_then(|samples| samples.checked_mul(4))
            .and_then(|payload| payload.checked_add(24))
            .ok_or(AssetError::LengthOverflow)
    }
}

pub(crate) fn pcm_header_shape(bytes: &[u8]) -> Result<PcmShape, AssetError> {
    let header = bytes.get(..24).ok_or(AssetError::InvalidHeader)?;
    if header.get(..8) != Some(b"PTYPCM2\0") {
        return Err(AssetError::InvalidHeader);
    }
    let rate = u32::from_le_bytes(
        header
            .get(8..12)
            .and_then(|b| b.try_into().ok())
            .ok_or(AssetError::InvalidHeader)?,
    );
    let channels = u32::from_le_bytes(
        header
            .get(12..16)
            .and_then(|b| b.try_into().ok())
            .ok_or(AssetError::InvalidHeader)?,
    );
    let frames = u64::from_le_bytes(
        header
            .get(16..24)
            .and_then(|b| b.try_into().ok())
            .ok_or(AssetError::InvalidHeader)?,
    );
    Ok(PcmShape::new(
        SourceSampleRate::try_from(
            DeviceSampleRate::new(rate).map_err(|_| AssetError::EmptyShape)?,
        )?,
        SourceChannelCount::try_from(channels)?,
        SourceFrameCount::try_from(frames)?,
    ))
}

pub(super) fn validate_pcm(bytes: &[u8]) -> Result<PcmShape, AssetError> {
    let shape = pcm_header_shape(bytes)?;
    let expected = shape.byte_length()?;
    let actual = u64::try_from(bytes.len()).map_err(|_| AssetError::LengthOverflow)?;
    if actual != expected {
        return Err(AssetError::LengthMismatch { expected, actual });
    }
    // Exact length is 24 + a multiple of four; no trailing bytes can be ignored.
    let payload = bytes.get(24..).ok_or(AssetError::InvalidHeader)?;
    for (index, chunk) in payload.as_chunks::<4>().0.iter().enumerate() {
        if !f32::from_le_bytes(*chunk).is_finite() {
            return Err(AssetError::NonFinitePcm { index });
        }
    }
    Ok(shape)
}
