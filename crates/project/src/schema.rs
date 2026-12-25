//! Shared closed-schema boundary helpers; no implicit defaults for nullable fields.

use serde::{Deserialize, Deserializer};

pub(crate) fn required_option<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(deserializer)
}

pub(crate) mod json;
