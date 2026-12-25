//! Bounded ZIP metadata admission without constructing the eager library index.
use super::{ArchiveError, ArchiveLimits, ZipOffset};
use crate::format::ByteLength;
use std::io::{Read, Seek, SeekFrom};

mod expansion;
use expansion::*;
mod footer;
use footer::*;

#[derive(Debug)]
pub(super) struct Entry {
    pub name: Vec<u8>,
    raw_name: Vec<u8>,
    unicode_override: bool,
    local_name: Vec<u8>,
    pub local: ZipOffset,
    pub data: ZipOffset,
    pub compressed: ByteLength,
    pub decoded: ByteLength,
    pub crc: u32,
    pub method: u16,
    pub flags: u16,
    external: u32,
    system: u16,
}
#[derive(Debug)]
pub(super) struct Directory {
    pub entries: Vec<Entry>,
    start: ZipOffset,
    end: ZipOffset,
    footer: ZipOffset,
}

pub(super) fn read<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<Directory, ArchiveError> {
    let footer = footer(reader, limits)?;
    let mut entries = Vec::new();
    let mut at = footer.start;
    while at < footer.end {
        if entries.len() >= footer.count {
            return Err(ArchiveError::Structure(
                "directory count differs from its entries",
            ));
        }
        reader.seek(SeekFrom::Start(at.get()))?;
        let mut header = [0_u8; 46];
        reader.read_exact(&mut header)?;
        if header.get(..4) != Some(b"PK\x01\x02") {
            return Err(ArchiveError::Structure("invalid central header"));
        }
        if u16_at(&header, 10)? == 99 {
            return Err(ArchiveError::Structure("unsupported AES member method"));
        }
        let name_len = usize::from(u16_at(&header, 28)?);
        let extra_len = usize::from(u16_at(&header, 30)?);
        let comment_len = u64::from(u16_at(&header, 32)?);
        let bytes = 46_u64
            .checked_add(u64::try_from(name_len).map_err(|_| ArchiveError::Overflow)?)
            .and_then(|n| n.checked_add(u64::try_from(extra_len).ok()?))
            .and_then(|n| n.checked_add(comment_len))
            .ok_or(ArchiveError::Overflow)?;
        let next = at.add(ByteLength::new(bytes))?;
        if next > footer.end {
            return Err(ArchiveError::Structure("central header escapes directory"));
        }
        let name = read_bytes(reader, name_len)?;
        let extra = read_bytes(reader, extra_len)?;
        let sizes = expanded(
            &extra,
            u32_at(&header, 24)?,
            u32_at(&header, 20)?,
            u32_at(&header, 42)?,
            u16_at(&header, 34)?,
        )?;
        if sizes.disk != 0 {
            return Err(ArchiveError::Structure("multipart member"));
        }
        entries.try_reserve(1)?;
        let (effective_name, unicode_override) = effective_name(&name, &extra)?;
        entries.push(Entry {
            name: effective_name,
            raw_name: name,
            unicode_override,
            local_name: Vec::new(),
            local: ZipOffset::new(sizes.offset),
            data: ZipOffset::new(0),
            compressed: ByteLength::new(sizes.compressed),
            decoded: ByteLength::new(sizes.decoded),
            crc: u32_at(&header, 16)?,
            method: u16_at(&header, 10)?,
            flags: u16_at(&header, 8)?,
            external: u32_at(&header, 38)?,
            system: u16_at(&header, 4)?,
        });
        at = next;
    }
    if entries.len() != footer.count {
        return Err(ArchiveError::Structure("directory entry count mismatch"));
    }
    let mut used = footer.used;
    for entry in &mut entries {
        local(reader, entry, footer.start, &mut used, limits)?;
    }
    Ok(Directory {
        entries,
        start: footer.start,
        end: footer.end,
        footer: footer.footer,
    })
}

fn local<R: Read + Seek>(
    reader: &mut R,
    entry: &mut Entry,
    directory: ZipOffset,
    used: &mut ByteLength,
    limits: ArchiveLimits,
) -> Result<(), ArchiveError> {
    if entry.local.add(ByteLength::new(30))? > directory {
        return Err(ArchiveError::Structure(
            "local header outside payload region",
        ));
    }
    reader.seek(SeekFrom::Start(entry.local.get()))?;
    let mut header = [0_u8; 30];
    reader.read_exact(&mut header)?;
    if header.get(..4) != Some(b"PK\x03\x04") {
        return Err(ArchiveError::Structure("invalid local header"));
    }
    let name_len = usize::from(u16_at(&header, 26)?);
    let extra_len = usize::from(u16_at(&header, 28)?);
    let length = 30_u64
        .checked_add(u64::try_from(name_len).map_err(|_| ArchiveError::Overflow)?)
        .and_then(|n| n.checked_add(u64::try_from(extra_len).ok()?))
        .ok_or(ArchiveError::Overflow)?;
    *used = ByteLength::new(
        used.get()
            .checked_add(length)
            .ok_or(ArchiveError::Overflow)?,
    );
    if used.get() > limits.metadata_bytes.get() {
        return Err(ArchiveError::MetadataLimit);
    }
    entry.data = entry.local.add(ByteLength::new(length))?;
    if entry.data.add(entry.compressed)? > directory {
        return Err(ArchiveError::Structure(
            "compressed member escapes payload region",
        ));
    }
    let name = read_bytes(reader, name_len)?;
    let extra = read_bytes(reader, extra_len)?;
    entry.local_name = effective_name(&name, &extra)?.0;
    if name != entry.raw_name
        || u16_at(&header, 6)? != entry.flags
        || u16_at(&header, 8)? != entry.method
    {
        return Err(ArchiveError::Structure("central/local member disagreement"));
    }
    let sizes = expanded(&extra, u32_at(&header, 22)?, u32_at(&header, 18)?, 0, 0)?;
    let crc = u32_at(&header, 14)?;
    if entry.flags & 8 == 0 {
        if crc != entry.crc
            || sizes.decoded != entry.decoded.get()
            || sizes.compressed != entry.compressed.get()
        {
            return Err(ArchiveError::Structure(
                "central/local sizes or CRC disagree",
            ));
        }
    } else if (crc != 0 && crc != entry.crc)
        || (sizes.decoded != 0 && sizes.decoded != entry.decoded.get())
        || (sizes.compressed != 0 && sizes.compressed != entry.compressed.get())
    {
        return Err(ArchiveError::Structure("invalid descriptor placeholders"));
    }
    Ok(())
}

impl Directory {
    pub fn document(&self, name: &'static str) -> Result<&Entry, ArchiveError> {
        let mut found = self
            .entries
            .iter()
            .filter(|entry| entry.name == name.as_bytes());
        let entry = found
            .next()
            .ok_or_else(|| ArchiveError::Missing(name.into()))?;
        if found.next().is_some() {
            return Err(ArchiveError::Structure("duplicate document member"));
        }
        Ok(entry)
    }
    pub fn validate_native<R: Read + Seek>(&mut self, reader: &mut R) -> Result<(), ArchiveError> {
        if self.end != self.footer {
            return Err(ArchiveError::Structure("undeclared directory trailer"));
        }
        let mut names = Vec::new();
        names.try_reserve_exact(self.entries.len())?;
        names.extend(self.entries.iter().map(|entry| entry.name.as_slice()));
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ArchiveError::Structure("duplicate member name"));
        }
        self.entries.sort_unstable_by_key(|entry| entry.local);
        let mut expected = ZipOffset::new(0);
        for (index, entry) in self.entries.iter().enumerate() {
            entry.validate_native()?;
            if entry.local != expected {
                return Err(ArchiveError::Structure(
                    "overlapping or undeclared local member",
                ));
            }
            let end = entry.data.add(entry.compressed)?;
            let next = self
                .entries
                .get(index + 1)
                .map_or(self.start, |next| next.local);
            if end > next {
                return Err(ArchiveError::Structure("overlapping compressed members"));
            }
            if entry.flags & 8 == 0 {
                if end != next {
                    return Err(ArchiveError::Structure("undeclared payload gap"));
                }
            } else {
                descriptor(reader, entry, end, next)?;
            }
            expected = next;
        }
        Ok(())
    }
}
impl Entry {
    pub(super) fn check_source_name_encoding(&self) -> Result<(), ArchiveError> {
        // With bit 11 clear, raw high bytes denote CP437, even if they happen
        // to form valid UTF-8. A Unicode Path override has already passed
        // validation in effective_name.
        if self.flags & 0x0800 == 0 && !self.name.is_ascii() && !self.unicode_override {
            return Err(ArchiveError::Structure(
                "unsupported legacy ZIP name encoding",
            ));
        }
        Ok(())
    }

    fn validate_native(&self) -> Result<(), ArchiveError> {
        let name = String::from_utf8_lossy(&self.name);
        let mode = self.external >> 16;
        let kind = mode & 0o170_000;
        if self.raw_name != self.name
            || self.local_name != self.name
            || self.name.is_empty()
            || self.name.contains(&b'\\')
            || self.name.contains(&0)
            || self.name.starts_with(b"/")
            || self.name.ends_with(b"/")
            || self
                .name
                .split(|byte| *byte == b'/')
                .any(|part| part.is_empty() || part == b"." || part == b"..")
            || self.name.contains(&b':')
        {
            return Err(ArchiveError::Member(name.into_owned()));
        }
        if self.method != 8
            || self.flags & !0x080e != 0
            || self.external & 0x10 != 0
            || (self.system >> 8 == 3 && kind != 0 && kind != 0o100_000)
        {
            return Err(ArchiveError::Member(name.into_owned()));
        }
        Ok(())
    }
}

fn descriptor<R: Read + Seek>(
    reader: &mut R,
    entry: &Entry,
    end: ZipOffset,
    next: ZipOffset,
) -> Result<(), ArchiveError> {
    let length = next
        .get()
        .checked_sub(end.get())
        .ok_or(ArchiveError::Overflow)?;
    if ![12, 16, 20, 24].contains(&length) {
        return Err(ArchiveError::Structure("invalid data descriptor length"));
    }
    reader.seek(SeekFrom::Start(end.get()))?;
    let bytes = read_bytes(
        reader,
        usize::try_from(length).map_err(|_| ArchiveError::Overflow)?,
    )?;
    let offset = if length == 16 || length == 24 {
        if bytes.get(..4) != Some(b"PK\x07\x08") {
            return Err(ArchiveError::Structure("invalid data descriptor signature"));
        }
        4
    } else {
        0
    };
    if u32_at(&bytes, offset)? != entry.crc {
        return Err(ArchiveError::Structure("descriptor CRC mismatch"));
    }
    let (compressed, decoded) = if length >= 20 {
        (u64_at(&bytes, offset + 4)?, u64_at(&bytes, offset + 12)?)
    } else {
        (
            u64::from(u32_at(&bytes, offset + 4)?),
            u64::from(u32_at(&bytes, offset + 8)?),
        )
    };
    if compressed != entry.compressed.get() || decoded != entry.decoded.get() {
        return Err(ArchiveError::Structure("descriptor size mismatch"));
    }
    Ok(())
}

fn read_bytes(reader: &mut impl Read, length: usize) -> Result<Vec<u8>, ArchiveError> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length)?;
    bytes.resize(length, 0);
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}
pub(super) fn u16_at(bytes: &[u8], at: usize) -> Result<u16, ArchiveError> {
    let value = bytes
        .get(at..at.checked_add(2).ok_or(ArchiveError::Overflow)?)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ArchiveError::Structure("truncated ZIP integer"))?;
    Ok(u16::from_le_bytes(value))
}
pub(super) fn u32_at(bytes: &[u8], at: usize) -> Result<u32, ArchiveError> {
    let value = bytes
        .get(at..at.checked_add(4).ok_or(ArchiveError::Overflow)?)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ArchiveError::Structure("truncated ZIP integer"))?;
    Ok(u32::from_le_bytes(value))
}
fn u64_at(bytes: &[u8], at: usize) -> Result<u64, ArchiveError> {
    let value = bytes
        .get(at..at.checked_add(8).ok_or(ArchiveError::Overflow)?)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ArchiveError::Structure("truncated ZIP integer"))?;
    Ok(u64::from_le_bytes(value))
}
