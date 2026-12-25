//! Effective names and expanded sizes of an entry.
use super::*;

/// Match the pinned V1 ZIP reader's sequential Unicode Path overrides. Legacy
/// dispatch uses the effective central name; native names must also agree with
/// their raw and local representations before publication.
pub(super) fn effective_name(raw: &[u8], extra: &[u8]) -> Result<(Vec<u8>, bool), ArchiveError> {
    let mut unicode_override = false;
    let mut name = Vec::new();
    name.try_reserve_exact(raw.len())?;
    name.extend_from_slice(raw);
    let mut at = 0;
    while at < extra.len() {
        let kind = u16_at(extra, at)?;
        let length = usize::from(u16_at(extra, at + 2)?);
        let start = at.checked_add(4).ok_or(ArchiveError::Overflow)?;
        let end = start.checked_add(length).ok_or(ArchiveError::Overflow)?;
        let value = extra
            .get(start..end)
            .ok_or(ArchiveError::Structure("truncated ZIP extra field"))?;
        match kind {
            0x000a => {
                let _metadata = zip::extra_fields::Ntfs::try_from_reader(
                    &mut std::io::Cursor::new(value),
                    u16::try_from(length).map_err(|_| ArchiveError::Overflow)?,
                )?;
            }
            0x5455 => {
                let _metadata = zip::extra_fields::ExtendedTimestamp::try_from_reader(
                    &mut std::io::Cursor::new(value),
                    u16::try_from(length).map_err(|_| ArchiveError::Overflow)?,
                    // V1 uses the strict local-header length rule in both headers.
                    true,
                )?;
            }
            // These alter metadata interpretation. Refuse explicitly until the
            // host implements their complete pinned-reader semantics.
            0x6375 | 0x9901 => {
                return Err(ArchiveError::Structure(
                    "unsupported ZIP semantic extra field",
                ));
            }
            _ => {}
        }
        if kind == 0x7075 {
            unicode_override = true;
            let checksum = u32_at(value, 1)?;
            let replacement = value
                .get(5..)
                .ok_or(ArchiveError::Structure("short Unicode Path field"))?;
            if crc32fast::hash(&name) != checksum || std::str::from_utf8(replacement).is_err() {
                return Err(ArchiveError::Structure("invalid Unicode Path override"));
            }
            name.clear();
            name.try_reserve_exact(replacement.len())?;
            name.extend_from_slice(replacement);
        }
        at = end;
    }
    Ok((name, unicode_override))
}

pub(super) struct Expanded {
    pub(super) decoded: u64,
    pub(super) compressed: u64,
    pub(super) offset: u64,
    pub(super) disk: u32,
}
pub(super) fn expanded(
    extra: &[u8],
    decoded: u32,
    compressed: u32,
    offset: u32,
    disk: u16,
) -> Result<Expanded, ArchiveError> {
    let mut at = 0;
    let mut zip64 = None;
    while at < extra.len() {
        let kind = u16_at(extra, at)?;
        let length = usize::from(u16_at(extra, at + 2)?);
        let start = at.checked_add(4).ok_or(ArchiveError::Overflow)?;
        let end = start.checked_add(length).ok_or(ArchiveError::Overflow)?;
        let value = extra
            .get(start..end)
            .ok_or(ArchiveError::Structure("truncated ZIP extra field"))?;
        if kind == 1 && zip64.replace(value).is_some() {
            return Err(ArchiveError::Structure("duplicate ZIP64 field"));
        }
        at = end;
    }
    let full = zip64.is_some_and(|value| value.len() >= 24);
    let mut cursor = 0;
    let mut long = |short: u32| -> Result<u64, ArchiveError> {
        if short != u32::MAX && !full {
            return Ok(u64::from(short));
        }
        let value = u64_at(
            zip64.ok_or(ArchiveError::Structure("missing ZIP64 field"))?,
            cursor,
        )?;
        cursor += 8;
        if short != u32::MAX && u64::from(short) != value {
            return Err(ArchiveError::Structure(
                "conflicting ZIP32/ZIP64 member values",
            ));
        }
        Ok(value)
    };
    let decoded = long(decoded)?;
    let compressed = long(compressed)?;
    let offset = long(offset)?;
    let disk = if disk == u16::MAX {
        u32_at(
            zip64.ok_or(ArchiveError::Structure("missing ZIP64 disk field"))?,
            cursor,
        )?
    } else {
        u32::from(disk)
    };
    Ok(Expanded {
        decoded,
        compressed,
        offset,
        disk,
    })
}
