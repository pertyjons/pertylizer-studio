//! Measured copy data-volume limits, not heap/time or lifetime-retention bounds.

use super::{CopyContext, CopyModelBindings, CopyModelError};
use crate::assets::CanonicalAssets;
use thiserror::Error;

macro_rules! count {
    ($name:ident, $raw:ty, $accessor:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        #[must_use]
        pub struct $name($raw);
        impl $name {
            pub const fn new(value: $raw) -> Self {
                Self(value)
            }
            pub const fn $accessor(self) -> $raw {
                self.0
            }
        }
    };
}
count!(CopyEntityCount, usize, as_usize);
count!(CopyChoiceCount, usize, as_usize);
count!(CopyByteCount, u64, as_u64);

/// Maximum measured quantities for a copy. Planning/input binding
/// allocation precedes these checks; captured documents are counted twice even
/// when source and destination refer to the same snapshot. Package sources count
/// their canonical body JSON instead of an invented project document. Independent copies
/// count the provisional document and generated tuning policies. Asset bytes describe
/// the final referenced set, not new allocations or owner-lifetime retained data.
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct CopyLimits {
    pub selected_entities: CopyEntityCount,
    pub binding_choices: CopyChoiceCount,
    pub captured_document_bytes: CopyByteCount,
    pub prepared_document_bytes: CopyByteCount,
    pub referenced_asset_bytes: CopyByteCount,
}
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum CopyAdmissionError {
    #[error("copy resource quantity overflow")]
    ArithmeticOverflow,
    #[error("selected entity count {actual:?} exceeds {limit:?}")]
    SelectedEntities {
        actual: CopyEntityCount,
        limit: CopyEntityCount,
    },
    #[error("explicit or generated binding/policy count {actual:?} exceeds {limit:?}")]
    BindingChoices {
        actual: CopyChoiceCount,
        limit: CopyChoiceCount,
    },
    #[error("combined captured document bytes {actual:?} exceed {limit:?}")]
    CapturedDocumentBytes {
        actual: CopyByteCount,
        limit: CopyByteCount,
    },
    #[error("prepared document bytes {actual:?} exceed {limit:?}")]
    PreparedDocumentBytes {
        actual: CopyByteCount,
        limit: CopyByteCount,
    },
    #[error("final referenced asset bytes {actual:?} exceed {limit:?}")]
    ReferencedAssetBytes {
        actual: CopyByteCount,
        limit: CopyByteCount,
    },
}
fn bytes(value: usize) -> Result<CopyByteCount, CopyAdmissionError> {
    Ok(CopyByteCount::new(
        u64::try_from(value).map_err(|_| CopyAdmissionError::ArithmeticOverflow)?,
    ))
}
fn add_bytes(
    left: CopyByteCount,
    right: CopyByteCount,
) -> Result<CopyByteCount, CopyAdmissionError> {
    Ok(CopyByteCount::new(
        left.as_u64()
            .checked_add(right.as_u64())
            .ok_or(CopyAdmissionError::ArithmeticOverflow)?,
    ))
}
pub(super) fn admit_source_length(
    encoded_length: usize,
    limits: CopyLimits,
) -> Result<(), CopyModelError> {
    let actual = bytes(encoded_length)?;
    if actual > limits.captured_document_bytes {
        return Err(CopyAdmissionError::CapturedDocumentBytes {
            actual,
            limit: limits.captured_document_bytes,
        }
        .into());
    }
    Ok(())
}
pub(super) fn admit_input(
    plan: &CopyContext,
    bindings: &CopyModelBindings<'_>,
    limits: CopyLimits,
) -> Result<(), CopyModelError> {
    let actual = CopyEntityCount::new(plan.mappings.len());
    if actual > limits.selected_entities {
        return Err(CopyAdmissionError::SelectedEntities {
            actual,
            limit: limits.selected_entities,
        }
        .into());
    }
    let actual = CopyChoiceCount::new(
        bindings
            .choice_count()
            .ok_or(CopyAdmissionError::ArithmeticOverflow)?,
    );
    if actual > limits.binding_choices {
        return Err(CopyAdmissionError::BindingChoices {
            actual,
            limit: limits.binding_choices,
        }
        .into());
    }
    let source = bytes(plan.source.encoded_length())?;
    let destination = bytes(plan.destination.encoded_length())?;
    let actual = add_bytes(source, destination)?;
    if actual > limits.captured_document_bytes {
        return Err(CopyAdmissionError::CapturedDocumentBytes {
            actual,
            limit: limits.captured_document_bytes,
        }
        .into());
    }
    Ok(())
}
pub(super) fn admit_result(
    encoded_length: usize,
    assets: &CanonicalAssets,
    limits: CopyLimits,
) -> Result<(), CopyModelError> {
    let actual = bytes(encoded_length)?;
    if actual > limits.prepared_document_bytes {
        return Err(CopyAdmissionError::PreparedDocumentBytes {
            actual,
            limit: limits.prepared_document_bytes,
        }
        .into());
    }
    let mut actual = CopyByteCount::new(0);
    for asset in assets.iter() {
        actual = add_bytes(actual, bytes(asset.bytes().len())?)?;
    }
    if actual > limits.referenced_asset_bytes {
        return Err(CopyAdmissionError::ReferencedAssetBytes {
            actual,
            limit: limits.referenced_asset_bytes,
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
