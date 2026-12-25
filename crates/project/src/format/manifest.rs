//! Admit manifest records incrementally before growing their owned collection.
use super::{
    AssetReadError, AssetRecord, AssetRecordFields, ByteLength, FormatError, FormatReadError,
    FormatReadLimits, ReadLimitKind, strict_read,
};
use crate::schema::json::Strict;
use serde::{
    Deserializer,
    de::{self, SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::fmt;

pub(super) fn decode(
    text: &str,
    json_bytes: ByteLength,
    limits: FormatReadLimits,
) -> Result<Vec<AssetRecord>, FormatError> {
    let mut admission = Admission {
        records: Vec::new(),
        total: json_bytes,
        limits,
    };
    let mut failure = None;
    let mut decoder = serde_json::Deserializer::from_str(text);
    let result = Strict(&mut decoder).deserialize_seq(Records {
        admission: &mut admission,
        failure: &mut failure,
    });
    if let Some(error) = failure {
        return Err(error);
    }
    result?;
    decoder.end()?;
    Ok(admission.records)
}

struct Admission {
    records: Vec<AssetRecord>,
    total: ByteLength,
    limits: FormatReadLimits,
}
impl Admission {
    fn admit(&mut self, raw: &str) -> Result<(), FormatError> {
        let count = self
            .records
            .len()
            .checked_add(2)
            .ok_or(FormatReadError::SizeOverflow)?;
        if count > self.limits.entries.get() {
            return Err(FormatReadError::Limit(ReadLimitKind::Entries).into());
        }
        let fields: AssetRecordFields = strict_read(raw)?;
        let record = AssetRecord::try_from(fields)?;
        let total = self.limits.add_record_bytes(self.total, &record)?;
        if self
            .records
            .last()
            .is_some_and(|last| last.id() >= record.id())
        {
            return Err(FormatError::AssetDeclaration(record.id()));
        }
        self.records
            .try_reserve(1)
            .map_err(|source| AssetReadError {
                asset: record.id(),
                source: source.into(),
            })?;
        self.records.push(record);
        self.total = total;
        Ok(())
    }
}

struct Records<'a> {
    admission: &'a mut Admission,
    failure: &'a mut Option<FormatError>,
}
impl<'de> Visitor<'de> for Records<'_> {
    type Value = ();
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a native asset record array")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut access: A) -> Result<(), A::Error> {
        while let Some(raw) = access.next_element::<&'de RawValue>()? {
            if let Err(error) = self.admission.admit(raw.get()) {
                *self.failure = Some(error);
                return Err(de::Error::custom("native asset manifest admission failed"));
            }
        }
        Ok(())
    }
}
