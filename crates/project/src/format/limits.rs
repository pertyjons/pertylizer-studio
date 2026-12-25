//! Trusted host admission profiles, never fields supplied by a project file.
use super::{AssetRecord, ByteLength, FormatError};
use crate::{
    assets::{AssetError, AssetId, CanonicalAsset, PcmShape},
    json::{CanonicalJsonBytes, CanonicalJsonDepth, CanonicalJsonLimits},
};

macro_rules! limit {
    ($name:ident, $raw:ty) => {
        /// Trusted maximum; zero deliberately refuses positive resource use.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[must_use]
        pub struct $name($raw);
        impl $name {
            pub const fn new(value: $raw) -> Self {
                Self(value)
            }
            pub const fn get(self) -> $raw {
                self.0
            }
        }
    };
}
limit!(ArchiveEntryLimit, usize);
limit!(PcmChannelLimit, u32);
limit!(PcmSampleRateLimit, u32);

/// Application configuration supplied before reading any archive member.
/// Limits reject source content; they never resample, clamp or repair it.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct FormatReadLimits {
    pub entries: ArchiveEntryLimit,
    pub json: CanonicalJsonLimits,
    pub asset_bytes: ByteLength,
    pub total_decoded_bytes: ByteLength,
    pub pcm_channels: PcmChannelLimit,
    pub pcm_sample_rate: PcmSampleRateLimit,
}
impl Default for FormatReadLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}
impl FormatReadLimits {
    pub const DEFAULT: Self = Self {
        entries: ArchiveEntryLimit::new(100_000),
        json: CanonicalJsonLimits {
            bytes: CanonicalJsonBytes::new(64 * 1024 * 1024),
            depth: CanonicalJsonDepth::MAX,
        },
        asset_bytes: ByteLength::new(8 * 1024 * 1024 * 1024),
        total_decoded_bytes: ByteLength::new(32 * 1024 * 1024 * 1024),
        pcm_channels: PcmChannelLimit::new(64),
        pcm_sample_rate: PcmSampleRateLimit::new(768_000),
    };

    pub fn check_manifest(
        self,
        json_bytes: ByteLength,
        records: &[AssetRecord],
    ) -> Result<(), FormatError> {
        let count = records
            .len()
            .checked_add(1)
            .ok_or(FormatReadError::SizeOverflow)?;
        if count > self.entries.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::Entries).into());
        }
        let json_limit =
            u64::try_from(self.json.bytes.get()).map_err(|_| FormatReadError::AddressSpace)?;
        if json_bytes.get() > json_limit {
            return Err(FormatReadError::Limit(ReadLimitKind::JsonBytes).into());
        }
        let mut total = json_bytes;
        if total.get() > self.total_decoded_bytes.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::TotalDecodedBytes).into());
        }
        for record in records {
            total = self.add_record_bytes(total, record)?;
        }
        Ok(())
    }

    pub(super) fn add_record_bytes(
        self,
        total: ByteLength,
        record: &AssetRecord,
    ) -> Result<ByteLength, AssetReadError> {
        let checked = (|| {
            self.check_asset_length(record.byte_length())?;
            let total = total
                .get()
                .checked_add(record.byte_length().get())
                .ok_or(FormatReadError::SizeOverflow)?;
            if total > self.total_decoded_bytes.get() {
                return Err(FormatReadError::Limit(ReadLimitKind::TotalDecodedBytes));
            }
            Ok(ByteLength::new(total))
        })();
        checked.map_err(|source| AssetReadError {
            asset: record.id(),
            source,
        })
    }

    pub(super) fn check_asset_length(self, bytes: ByteLength) -> Result<(), FormatReadError> {
        if bytes.get() > self.asset_bytes.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::AssetBytes));
        }
        let _addressable = addressable_length(bytes)?;
        Ok(())
    }

    pub(super) fn check_pcm_shape(self, shape: PcmShape) -> Result<(), FormatReadError> {
        if shape.channels().as_u32() > self.pcm_channels.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::PcmChannels));
        }
        if shape.rate().as_device_rate().as_u32() > self.pcm_sample_rate.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::PcmSampleRate));
        }
        Ok(())
    }

    pub(super) fn check_asset(self, asset: &CanonicalAsset) -> Result<(), FormatReadError> {
        self.check_asset_length(ByteLength::new(asset.payload_bytes()?.as_u64()))?;
        if let Some(shape) = asset.pcm_shape() {
            self.check_pcm_shape(shape)?;
        }
        Ok(())
    }
}

pub(super) fn addressable_length(bytes: ByteLength) -> Result<usize, FormatReadError> {
    let length = usize::try_from(bytes.get()).map_err(|_| FormatReadError::AddressSpace)?;
    // Vec<u8> layouts cannot exceed isize::MAX bytes. Checking usize alone
    // would admit impossible buffers, particularly on 32-bit hosts.
    if length > usize::MAX / 2 {
        return Err(FormatReadError::AddressSpace);
    }
    Ok(length)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadLimitKind {
    Entries,
    JsonBytes,
    AssetBytes,
    TotalDecodedBytes,
    PcmChannels,
    PcmSampleRate,
}

#[derive(Debug, thiserror::Error)]
pub enum FormatReadError {
    #[error("native format read exceeds trusted {0:?} limit")]
    Limit(ReadLimitKind),
    #[error("native format size arithmetic overflow")]
    SizeOverflow,
    #[error("native format size does not fit this platform's address space")]
    AddressSpace,
    #[error("member decoded length differs from its declared length {declared:?}")]
    MemberLength { declared: ByteLength },
    #[error("native read budget was already refused; start a new explicit read operation")]
    Refused,
    #[error("decoded-member reader returned more bytes than requested")]
    ReaderContract,
    #[error("member allocation has excess capacity that cannot be shrunk fallibly")]
    AllocationLayout,
    #[error("cannot allocate native member buffer: {0}")]
    Allocation(#[from] std::collections::TryReserveError),
    #[error("native member I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("native project JSON is not UTF-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    #[error(transparent)]
    Asset(#[from] AssetError),
}

/// Preserve the affected identity even for I/O, header and sample failures.
#[derive(Debug, thiserror::Error)]
#[error("native asset {asset}: {source}")]
pub struct AssetReadError {
    pub asset: AssetId,
    #[source]
    pub source: FormatReadError,
}
