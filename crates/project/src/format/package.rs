//! Cold standalone JSON members. Archive I/O and destination publication are separate.
use super::{
    AssetClosureMismatch, AssetRecord, ByteLength, FormatError, FormatReadError, FormatReadLimits,
    asset_records, bounded_fields, check_asset_closure, manifest, strict_read,
    validate_asset_records,
};
use crate::{
    assets::CanonicalAssets,
    standalone::{
        PackageValidationError, PresetCandidate, TemplateCandidate, ValidatedPreset,
        ValidatedTemplate,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const VERSION: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageKind {
    Preset,
    Template,
}
impl PackageKind {
    const fn format(self) -> &'static str {
        match self {
            Self::Preset => "pertylizer-preset",
            Self::Template => "pertylizer-template",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PackageFormatError {
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error(transparent)]
    Body(#[from] PackageValidationError),
}

/// Dispatch after shared bounded lexical admission, before body/manifest decoding.
/// Project and V1 inputs never acquire standalone authority through this path.
pub fn dispatch_package(text: &str, limits: FormatReadLimits) -> Result<PackageKind, FormatError> {
    let fields = bounded_fields(text, limits)?;
    if fields.contains_key("file_type") {
        return Err(FormatError::InvalidDispatch);
    }
    let format = fields.get("format").ok_or(FormatError::InvalidDispatch)?;
    let version = fields.get("version").ok_or(FormatError::InvalidDispatch)?;
    let format: String = strict_read(format.get())?;
    let unsupported = || FormatError::Unsupported {
        format: format.clone(),
        version: version.get().to_owned(),
    };
    let kind = match format.as_str() {
        "pertylizer-preset" => PackageKind::Preset,
        "pertylizer-template" => PackageKind::Template,
        _ => return Err(unsupported()),
    };
    let version: u64 = strict_read(version.get()).map_err(|_| unsupported())?;
    if version != VERSION {
        return Err(unsupported());
    }
    Ok(kind)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedEnvelope<'a> {
    #[serde(rename = "format")]
    _format: String,
    #[serde(rename = "version")]
    _version: u64,
    #[serde(borrow)]
    body: &'a RawValue,
    #[serde(borrow)]
    assets: &'a RawValue,
}

enum Candidate {
    Preset(PresetCandidate),
    Template(Box<TemplateCandidate>),
}

/// Bounded decoded data, still requiring exact manifest/assets and body validation.
#[must_use]
pub struct DecodedPackage {
    candidate: Candidate,
    records: Vec<AssetRecord>,
    limits: FormatReadLimits,
}
impl DecodedPackage {
    pub fn decode(text: &str, limits: FormatReadLimits) -> Result<Self, PackageFormatError> {
        let kind = dispatch_package(text, limits)?;
        let envelope: BorrowedEnvelope<'_> = strict_read(text).map_err(FormatError::from)?;
        let json_bytes = ByteLength::new(
            u64::try_from(text.len())
                .map_err(|_| FormatError::from(FormatReadError::AddressSpace))?,
        );
        let records = manifest::decode(envelope.assets.get(), json_bytes, limits)?;
        let candidate = match kind {
            PackageKind::Preset => {
                Candidate::Preset(strict_read(envelope.body.get()).map_err(FormatError::from)?)
            }
            PackageKind::Template => {
                Candidate::Template(strict_read(envelope.body.get()).map_err(FormatError::from)?)
            }
        };
        Ok(Self {
            candidate,
            records,
            limits,
        })
    }

    pub fn asset_records(&self) -> &[AssetRecord] {
        &self.records
    }

    /// Takes custody of the exact immutable store; no destination is consulted.
    pub fn validate(self, assets: CanonicalAssets) -> Result<ValidatedPackage, PackageFormatError> {
        let declared: BTreeSet<_> = self.records.iter().map(AssetRecord::id).collect();
        let supplied: BTreeSet<_> = assets
            .iter()
            .map(crate::assets::CanonicalAsset::id)
            .collect();
        check_asset_closure(
            &declared,
            &supplied,
            AssetClosureMismatch::MissingPayload,
            AssetClosureMismatch::UndeclaredPayload,
        )?;
        validate_asset_records(&self.records, &assets, self.limits)?;
        // Body admission additionally proves exact content -> resource -> asset reachability.
        Ok(match self.candidate {
            Candidate::Preset(candidate) => {
                ValidatedPackage::Preset(Box::new(candidate.validate(assets)?))
            }
            Candidate::Template(candidate) => {
                ValidatedPackage::Template(Box::new(candidate.validate(assets)?))
            }
        })
    }
}

/// Validated standalone data, never a project/open instance or publication grant.
#[derive(Debug)]
#[must_use]
pub enum ValidatedPackage {
    Preset(Box<ValidatedPreset>),
    Template(Box<ValidatedTemplate>),
}

#[derive(Serialize)]
struct WrittenEnvelope<'a, T> {
    format: &'static str,
    version: u64,
    body: &'a T,
    assets: &'a [AssetRecord],
}

impl ValidatedPackage {
    pub const fn kind(&self) -> PackageKind {
        match self {
            Self::Preset(_) => PackageKind::Preset,
            Self::Template(_) => PackageKind::Template,
        }
    }
    pub fn assets(&self) -> &CanonicalAssets {
        match self {
            Self::Preset(preset) => preset.assets(),
            Self::Template(template) => template.assets(),
        }
    }

    /// Direct typed serialization preserves the canonical graph/scalar representation.
    pub fn encode(&self, limits: FormatReadLimits) -> Result<String, FormatError> {
        let records = asset_records(self.assets(), limits)?;
        let format = self.kind().format();
        let encoded = match self {
            Self::Preset(preset) => serde_json::to_string(&WrittenEnvelope {
                format,
                version: VERSION,
                body: preset.body(),
                assets: &records,
            })?,
            Self::Template(template) => serde_json::to_string(&WrittenEnvelope {
                format,
                version: VERSION,
                body: template.body(),
                assets: &records,
            })?,
        };
        let _kind = dispatch_package(&encoded, limits)?;
        limits.check_manifest(
            ByteLength::new(
                u64::try_from(encoded.len()).map_err(|_| FormatReadError::AddressSpace)?,
            ),
            &records,
        )?;
        Ok(encoded)
    }

    pub fn semantic_digest(&self) -> Result<SemanticPackageDigest, FormatError> {
        let mut writer = HashWriter(Sha256::new());
        writer.0.update(b"pertylizer-standalone-semantic\0");
        writer.0.update(self.kind().format().as_bytes());
        writer.0.update([0]);
        writer.0.update(VERSION.to_le_bytes());
        match self {
            Self::Preset(preset) => serde_json::to_writer(&mut writer, preset.body())?,
            Self::Template(template) => serde_json::to_writer(&mut writer, template.body())?,
        }
        Ok(SemanticPackageDigest(writer.0.finalize().into()))
    }
}

/// Authored body identity with a separate standalone kind/version domain.
/// Canonical source asset identities are included through the exact body closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SemanticPackageDigest([u8; 32]);
impl SemanticPackageDigest {
    pub const fn bytes(self) -> [u8; 32] {
        self.0
    }
}

struct HashWriter(Sha256);
impl std::io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
