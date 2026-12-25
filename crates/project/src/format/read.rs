//! Incremental decoded-member reads; the container owns member/path validation.
use super::limits::addressable_length;
use super::{
    AssetReadError, AssetRecord, ByteLength, FormatReadError, FormatReadLimits, ReadLimitKind,
};
use crate::assets::{AssetEncoding, CanonicalAsset, pcm_header_shape};
use std::io::Read;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BudgetState {
    Ready,
    Refused,
}

/// One archive's shared admission budget. Any refusal poisons this operation;
/// callers cannot reuse unused quotas to continue publishing a partial package.
#[must_use]
pub struct FormatReadBudget {
    limits: FormatReadLimits,
    remaining_entries: RemainingEntryCount,
    remaining_bytes: ByteLength,
    state: BudgetState,
}
impl FormatReadBudget {
    pub const fn new(limits: FormatReadLimits) -> Self {
        Self {
            remaining_entries: RemainingEntryCount(limits.entries.get()),
            remaining_bytes: limits.total_decoded_bytes,
            limits,
            state: BudgetState::Ready,
        }
    }

    pub fn read_json(
        &mut self,
        reader: impl Read,
        declared: ByteLength,
    ) -> Result<String, FormatReadError> {
        let result = self
            .read_payload(reader, declared, MemberKind::Json)
            .and_then(|bytes| String::from_utf8(bytes).map_err(FormatReadError::from));
        self.finish(result)
    }

    /// Admit an uninterpreted source member before format-specific conversion.
    pub(crate) fn read_source(
        &mut self,
        reader: impl Read,
        declared: ByteLength,
    ) -> Result<Vec<u8>, FormatReadError> {
        let result = self.read_payload(reader, declared, MemberKind::Source);
        self.finish(result)
    }

    pub fn read_asset(
        &mut self,
        reader: impl Read,
        record: &AssetRecord,
    ) -> Result<CanonicalAsset, AssetReadError> {
        let kind = match record.encoding() {
            AssetEncoding::PcmF32LeV1 => MemberKind::Pcm,
            AssetEncoding::SourceBytesV1 => MemberKind::Source,
        };
        let result = self
            .read_payload(reader, record.byte_length(), kind)
            .and_then(|bytes| {
                // into_boxed_slice performs no shrink/allocation when len == capacity.
                // Refuse unusual allocator layouts instead of an infallible shrink.
                if bytes.len() != bytes.capacity() {
                    return Err(FormatReadError::AllocationLayout);
                }
                CanonicalAsset::from_claimed_bytes(
                    record.id(),
                    record.encoding(),
                    bytes.into_boxed_slice(),
                )
                .map_err(FormatReadError::from)
            });
        self.finish(result).map_err(|source| AssetReadError {
            asset: record.id(),
            source,
        })
    }

    fn finish<T>(&mut self, result: Result<T, FormatReadError>) -> Result<T, FormatReadError> {
        if result.is_err() {
            self.state = BudgetState::Refused;
        }
        result
    }

    fn read_payload(
        &mut self,
        mut reader: impl Read,
        declared: ByteLength,
        kind: MemberKind,
    ) -> Result<Vec<u8>, FormatReadError> {
        if self.state != BudgetState::Ready {
            return Err(FormatReadError::Refused);
        }
        let maximum = match kind {
            MemberKind::Json => u64::try_from(self.limits.json.bytes.get())
                .map_err(|_| FormatReadError::AddressSpace)?,
            MemberKind::Pcm | MemberKind::Source => self.limits.asset_bytes.get(),
        };
        if declared.get() > maximum {
            return Err(FormatReadError::Limit(if kind == MemberKind::Json {
                ReadLimitKind::JsonBytes
            } else {
                ReadLimitKind::AssetBytes
            }));
        }
        let expected = addressable_length(declared)?;
        self.remaining_entries = RemainingEntryCount(
            self.remaining_entries
                .0
                .checked_sub(1)
                .ok_or(FormatReadError::Limit(ReadLimitKind::Entries))?,
        );
        self.remaining_bytes = ByteLength::new(
            self.remaining_bytes
                .get()
                .checked_sub(declared.get())
                .ok_or(FormatReadError::Limit(ReadLimitKind::TotalDecodedBytes))?,
        );
        let mut bytes = Vec::new();
        if kind == MemberKind::Pcm {
            if expected < 24 {
                return Err(FormatReadError::MemberLength { declared });
            }
            let mut header = [0_u8; 24];
            let mut offset = 0;
            while offset < header.len() {
                let read = read_checked(&mut reader, &mut header[offset..])?;
                if read == 0 {
                    return Err(FormatReadError::MemberLength { declared });
                }
                // read_checked proves read <= header.len() - offset.
                offset += read;
            }
            let shape = pcm_header_shape(&header)?;
            self.limits.check_pcm_shape(shape)?;
            if shape.byte_length()? != declared.get() {
                return Err(FormatReadError::MemberLength { declared });
            }
            append(&mut bytes, &header, expected)?;
        }
        let mut scratch = [0_u8; 8192];
        while bytes.len() < expected {
            let count = scratch.len().min(expected - bytes.len());
            let read = read_checked(&mut reader, &mut scratch[..count])?;
            if read == 0 {
                return Err(FormatReadError::MemberLength { declared });
            }
            append(&mut bytes, &scratch[..read], expected)?;
        }
        if read_checked(&mut reader, &mut scratch[..1])? != 0 {
            return Err(FormatReadError::MemberLength { declared });
        }
        Ok(bytes)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberKind {
    Json,
    Pcm,
    Source,
}

#[derive(Debug, Clone, Copy)]
#[must_use]
struct RemainingEntryCount(usize);

fn read_checked(reader: &mut impl Read, buffer: &mut [u8]) -> Result<usize, FormatReadError> {
    loop {
        match reader.read(buffer) {
            Ok(count) if count <= buffer.len() => return Ok(count),
            Ok(_) => return Err(FormatReadError::ReaderContract),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        }
    }
}

fn append(bytes: &mut Vec<u8>, chunk: &[u8], expected: usize) -> Result<(), FormatReadError> {
    let needed = bytes
        .len()
        .checked_add(chunk.len())
        .ok_or(FormatReadError::SizeOverflow)?;
    if needed > expected {
        return Err(FormatReadError::MemberLength {
            declared: ByteLength::new(
                u64::try_from(expected).map_err(|_| FormatReadError::AddressSpace)?,
            ),
        });
    }
    if needed > bytes.capacity() {
        let capacity = bytes.capacity().saturating_mul(2).max(needed).min(expected);
        bytes.try_reserve_exact(capacity - bytes.len())?;
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}
