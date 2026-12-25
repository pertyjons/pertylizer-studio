//! Locate and check the end-of-directory records.
use super::*;

pub(super) struct Footer {
    pub(super) start: ZipOffset,
    pub(super) end: ZipOffset,
    pub(super) footer: ZipOffset,
    pub(super) count: usize,
    pub(super) used: ByteLength,
}

pub(super) fn footer<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<Footer, ArchiveError> {
    if limits.metadata_bytes.get() < 22 {
        return Err(ArchiveError::MetadataLimit);
    }
    let length = reader.seek(SeekFrom::End(0))?;
    if length > limits.input_bytes.get() {
        return Err(ArchiveError::InputLimit);
    }
    let scan = length.min(65_557).min(limits.metadata_bytes.get());
    let scan_len = usize::try_from(scan).map_err(|_| ArchiveError::Overflow)?;
    reader.seek(SeekFrom::Start(
        length.checked_sub(scan).ok_or(ArchiveError::Overflow)?,
    ))?;
    let bytes = read_bytes(reader, scan_len)?;
    let mut selected = None;
    for at in (0..bytes.len().saturating_sub(21)).rev() {
        if bytes.get(at..at + 4) == Some(b"PK\x05\x06")
            && at
                .checked_add(22)
                .and_then(|n| n.checked_add(usize::from(u16_at(&bytes, at + 20).ok()?)))
                .is_some_and(|end| end <= bytes.len())
        {
            if at + 22 + usize::from(u16_at(&bytes, at + 20)?) != bytes.len() {
                return Err(ArchiveError::Structure(
                    "ambiguous or trailing directory footer",
                ));
            }
            selected = Some(at);
            break;
        }
    }
    let at = selected.ok_or(ArchiveError::Structure(
        "missing or trailing end-of-directory record",
    ))?;
    let absolute = ZipOffset::new(length - scan).add(ByteLength::new(
        u64::try_from(at).map_err(|_| ArchiveError::Overflow)?,
    ))?;
    let header = bytes
        .get(at..at + 22)
        .ok_or(ArchiveError::Structure("short directory footer"))?;
    if u16_at(header, 4)? != 0 || u16_at(header, 6)? != 0 {
        return Err(ArchiveError::Structure("multipart archive"));
    }
    let mut count = u64::from(u16_at(header, 10)?);
    if u16_at(header, 8)? != u16_at(header, 10)? {
        return Err(ArchiveError::Structure("split entry count"));
    }
    let mut size = u64::from(u32_at(header, 12)?);
    let mut start = u64::from(u32_at(header, 16)?);
    let mut footer_start = absolute;
    let locator = absolute.get().checked_sub(20);
    let mut locator_bytes = [0_u8; 20];
    let has_locator = if let Some(offset) = locator {
        reader.seek(SeekFrom::Start(offset))?;
        reader.read_exact(&mut locator_bytes)?;
        locator_bytes.get(..4) == Some(b"PK\x06\x07")
    } else {
        false
    };
    if has_locator {
        if u32_at(&locator_bytes, 4)? != 0 || u32_at(&locator_bytes, 16)? != 1 {
            return Err(ArchiveError::Structure("multipart ZIP64 archive"));
        }
        let offset = u64_at(&locator_bytes, 8)?;
        if offset >= absolute.get() - 20 {
            return Err(ArchiveError::Structure("invalid ZIP64 footer offset"));
        }
        reader.seek(SeekFrom::Start(offset))?;
        let mut record = [0_u8; 56];
        reader.read_exact(&mut record)?;
        if record.get(..4) != Some(b"PK\x06\x06") || u64_at(&record, 4)? < 44 {
            return Err(ArchiveError::Structure("invalid ZIP64 footer"));
        }
        if offset
            .checked_add(12)
            .and_then(|n| n.checked_add(u64_at(&record, 4).ok()?))
            != locator
        {
            return Err(ArchiveError::Structure("ZIP64 footer length mismatch"));
        }
        if u32_at(&record, 16)? != 0
            || u32_at(&record, 20)? != 0
            || u64_at(&record, 24)? != u64_at(&record, 32)?
        {
            return Err(ArchiveError::Structure("split ZIP64 directory"));
        }
        let n = u64_at(&record, 32)?;
        let s = u64_at(&record, 40)?;
        let o = u64_at(&record, 48)?;
        if (count != u64::from(u16::MAX) && count != n)
            || (size != u64::from(u32::MAX) && size != s)
            || (start != u64::from(u32::MAX) && start != o)
        {
            return Err(ArchiveError::Structure("conflicting ZIP32/ZIP64 footer"));
        }
        count = n;
        size = s;
        start = o;
        footer_start = ZipOffset::new(offset);
    } else if count == u64::from(u16::MAX)
        || size == u64::from(u32::MAX)
        || start == u64::from(u32::MAX)
    {
        return Err(ArchiveError::Structure("missing ZIP64 footer"));
    }
    let count = usize::try_from(count).map_err(|_| ArchiveError::EntryLimit)?;
    if count > limits.format.entries.get() {
        return Err(ArchiveError::EntryLimit);
    }
    let end = ZipOffset::new(start).add(ByteLength::new(size))?;
    if end > footer_start {
        return Err(ArchiveError::Structure("directory overlaps footer"));
    }
    let metadata = size
        .checked_add(
            length
                .checked_sub(end.get())
                .ok_or(ArchiveError::Overflow)?,
        )
        .ok_or(ArchiveError::Overflow)?;
    if metadata > limits.metadata_bytes.get() {
        return Err(ArchiveError::MetadataLimit);
    }
    Ok(Footer {
        start: ZipOffset::new(start),
        end,
        footer: footer_start,
        count,
        used: ByteLength::new(metadata),
    })
}
