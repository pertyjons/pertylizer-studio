//! Bounded source container access for explicit conversion. Names are inert
//! labels. Nothing is extracted to a filesystem or admitted as a native project.
use super::{ArchiveError, ArchiveLimits, directory, member};
use crate::format::FormatReadBudget;
use std::io::{Read, Seek};

pub struct SourceArchiveMember {
    name: String,
    payload: Vec<u8>,
}

impl SourceArchiveMember {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

#[must_use]
pub struct ArchiveMemberCount(usize);
impl ArchiveMemberCount {
    pub const fn get(self) -> usize {
        self.0
    }
}

/// Preserve central-directory order and every entry, including repeated names,
/// so a converter can check its complete inventory before publishing content.
pub struct SourceArchiveMembers<R> {
    reader: R,
    entries: std::vec::IntoIter<directory::Entry>,
    budget: FormatReadBudget,
}

impl<R: Read + Seek> SourceArchiveMembers<R> {
    pub fn open(mut reader: R, limits: ArchiveLimits) -> Result<Self, ArchiveError> {
        let directory = directory::read(&mut reader, limits)?;
        Ok(Self {
            reader,
            entries: directory.entries.into_iter(),
            budget: FormatReadBudget::new(limits.format),
        })
    }

    pub fn remaining(&self) -> ArchiveMemberCount {
        ArchiveMemberCount(self.entries.len())
    }
}

impl<R: Read + Seek> Iterator for SourceArchiveMembers<R> {
    type Item = Result<SourceArchiveMember, ArchiveError>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.entries.next()?;
        let result = (|| {
            entry.check_source_name_encoding()?;
            let payload = member::decode(&mut self.reader, &entry, |input| {
                Ok(self.budget.read_source(input, entry.decoded)?)
            })?;
            let name = String::from_utf8(entry.name)
                .map_err(|_| ArchiveError::Structure("invalid UTF-8 ZIP member name"))?;
            Ok(SourceArchiveMember { name, payload })
        })();
        if result.is_err() {
            self.entries = Vec::new().into_iter();
        }
        Some(result)
    }
}
