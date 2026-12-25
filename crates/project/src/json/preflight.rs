//! Borrow raw lexemes: no Value buffer, floating-point parse, or duplicate erasure.
use super::{CanonicalJsonDepth, CanonicalJsonError};
use serde::{
    Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{collections::BTreeSet, fmt};

type Result<T> = std::result::Result<T, CanonicalJsonError>;
pub(crate) fn check(text: &str, limit: CanonicalJsonDepth) -> Result<()> {
    let raw: &RawValue = serde_json::from_str(text).map_err(|source| CanonicalJsonError::Json {
        path: String::new(),
        source,
    })?;
    value(raw.get(), "", 0, limit)
}
fn value(text: &str, path: &str, parent_depth: usize, limit: CanonicalJsonDepth) -> Result<()> {
    let first = text.as_bytes().first().copied();
    if !matches!(first, Some(b'{' | b'[')) {
        return Ok(());
    }
    let depth = parent_depth
        .checked_add(1)
        .ok_or_else(|| CanonicalJsonError::Depth {
            path: path.into(),
            limit,
        })?;
    if depth > limit.get() {
        return Err(CanonicalJsonError::Depth {
            path: path.into(),
            limit,
        });
    }
    let mut de = serde_json::Deserializer::from_str(text);
    let mut failure = None;
    let scan = Scan {
        path,
        depth,
        limit,
        failure: &mut failure,
    };
    let result = if first == Some(b'{') {
        de.deserialize_map(scan)
    } else {
        de.deserialize_seq(scan)
    };
    if let Some(error) = failure {
        return Err(error);
    }
    result.map_err(|source| CanonicalJsonError::Json {
        path: path.into(),
        source,
    })?;
    de.end().map_err(|source| CanonicalJsonError::Json {
        path: path.into(),
        source,
    })
}
struct Scan<'a> {
    path: &'a str,
    depth: usize,
    limit: CanonicalJsonDepth,
    failure: &'a mut Option<CanonicalJsonError>,
}
impl Scan<'_> {
    fn child<E: de::Error>(&mut self, text: &str, path: &str) -> std::result::Result<(), E> {
        if let Err(error) = value(text, path, self.depth, self.limit) {
            *self.failure = Some(error);
            return Err(de::Error::custom("canonical JSON preflight failed"));
        }
        Ok(())
    }
}
impl<'de> Visitor<'de> for Scan<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON container")
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut access: A) -> std::result::Result<(), A::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = access.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                *self.failure = Some(CanonicalJsonError::DuplicateKey {
                    path: self.path.into(),
                    key,
                });
                return Err(de::Error::custom("duplicate canonical JSON key"));
            }
            let raw: &'de RawValue = access.next_value()?;
            let path = format!(
                "{}/{}",
                self.path,
                key.replace('~', "~0").replace('/', "~1")
            );
            self.child(raw.get(), &path)?;
        }
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut access: A) -> std::result::Result<(), A::Error> {
        let mut index = 0_usize;
        while let Some(raw) = access.next_element::<&'de RawValue>()? {
            let path = format!("{}/{index}", self.path);
            self.child(raw.get(), &path)?;
            index = index
                .checked_add(1)
                .ok_or_else(|| de::Error::custom("JSON array index overflow"))?;
        }
        Ok(())
    }
}
