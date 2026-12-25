//! Cold native envelope processing. Container I/O and Application publication are separate steps.
use crate::{
    assets::{AssetEncoding, AssetId, CanonicalAssets},
    document::{DocumentError, ProjectCandidate, ProjectDocument},
    json::{CanonicalJsonBytes, CanonicalJsonError, preflight},
    schema::json::Strict,
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const FORMAT: &str = "pertylizer-project";
const VERSION: u64 = 3;
mod limits;
mod manifest;
mod publication;
pub use publication::{PublicationError, PublicationId};
pub mod package;
mod read;
pub use limits::{
    ArchiveEntryLimit, AssetReadError, FormatReadError, FormatReadLimits, PcmChannelLimit,
    PcmSampleRateLimit, ReadLimitKind,
};
pub use read::FormatReadBudget;

/// Serialized asset byte count, independent of platform address size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
#[must_use]
pub struct ByteLength(u64);
impl ByteLength {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// One manifest declaration. Path is checked against digest and encoding on admission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(into = "AssetRecordFields")]
#[must_use]
pub struct AssetRecord {
    id: AssetId,
    path: CanonicalAssetPath,
    byte_length: ByteLength,
    encoding: AssetEncoding,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetRecordFields {
    id: AssetId,
    path: String,
    byte_length: ByteLength,
    encoding: AssetEncoding,
}
impl TryFrom<AssetRecordFields> for AssetRecord {
    type Error = FormatError;
    fn try_from(fields: AssetRecordFields) -> Result<Self, Self::Error> {
        let path = CanonicalAssetPath::for_asset(fields.id, fields.encoding);
        if fields.path != path.as_str() {
            return Err(FormatError::AssetDeclaration(fields.id));
        }
        Ok(Self {
            id: fields.id,
            path,
            byte_length: fields.byte_length,
            encoding: fields.encoding,
        })
    }
}
impl From<AssetRecord> for AssetRecordFields {
    fn from(record: AssetRecord) -> Self {
        Self {
            id: record.id,
            path: record.path.0,
            byte_length: record.byte_length,
            encoding: record.encoding,
        }
    }
}
impl AssetRecord {
    pub const fn id(&self) -> AssetId {
        self.id
    }
    pub const fn path(&self) -> &CanonicalAssetPath {
        &self.path
    }
    pub const fn byte_length(&self) -> ByteLength {
        self.byte_length
    }
    pub const fn encoding(&self) -> AssetEncoding {
        self.encoding
    }
}

/// Closed archive member path, constructed only from a verified asset identity and encoding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[must_use]
pub struct CanonicalAssetPath(String);
impl CanonicalAssetPath {
    fn for_asset(id: AssetId, encoding: AssetEncoding) -> Self {
        let digest = id.to_string();
        let extension = match encoding {
            AssetEncoding::PcmF32LeV1 => "pcm",
            AssetEncoding::SourceBytesV1 => "bin",
        };
        Self(format!("assets/{}.{extension}", &digest[7..]))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AssetClosureMismatch {
    #[error("referenced asset has no manifest declaration")]
    UndeclaredReference,
    #[error("manifest asset is not referenced by the document")]
    UnreferencedDeclaration,
    #[error("declared asset payload is missing")]
    MissingPayload,
    #[error("supplied asset payload has no manifest declaration")]
    UndeclaredPayload,
    #[error("referenced asset payload is missing")]
    MissingReferencedPayload,
    #[error("supplied asset payload is not referenced by the document")]
    UnreferencedPayload,
}

#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    #[error(transparent)]
    AssetRead(#[from] AssetReadError),
    #[error(transparent)]
    Read(#[from] FormatReadError),
    #[error(transparent)]
    Admission(#[from] CanonicalJsonError),
    #[error("native envelope JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported native format {format:?}, version {version}")]
    Unsupported { format: String, version: String },
    #[error("ambiguous or missing envelope discriminator/version")]
    InvalidDispatch,
    #[error("V1 project {0:?} requires the separate best-effort converter")]
    RequiresConversion(LegacyProjectVersion),
    #[error("invalid, duplicate or unordered asset declaration {0}")]
    AssetDeclaration(AssetId),
    #[error("asset {asset}: {mismatch}")]
    AssetClosure {
        asset: AssetId,
        mismatch: AssetClosureMismatch,
    },
    #[error("asset bytes differ from manifest declaration {0}")]
    AssetContent(AssetId),
    #[error("native document validation: {0}")]
    Document(#[source] Box<DocumentError>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BorrowedEnvelope<'a> {
    #[serde(rename = "format")]
    _format: String,
    #[serde(rename = "version")]
    _version: u64,
    publication: PublicationId,
    #[serde(borrow)]
    document: &'a RawValue,
    #[serde(borrow)]
    assets: &'a RawValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyProjectVersion {
    V1_0,
    V1_1,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeKind {
    NativeV3,
    LegacyProject(LegacyProjectVersion),
}

fn strict_read<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, serde_json::Error> {
    let mut decoder = serde_json::Deserializer::from_str(text);
    let result = T::deserialize(Strict(&mut decoder))?;
    decoder.end()?;
    Ok(result)
}

/// Shared lexical/size admission before any format-specific body is owned.
fn bounded_fields(
    text: &str,
    limits: FormatReadLimits,
) -> Result<BTreeMap<String, &RawValue>, FormatError> {
    if text.len() > limits.json.bytes.get() {
        return Err(CanonicalJsonError::Bytes {
            required: CanonicalJsonBytes::new(text.len()),
            limit: limits.json.bytes,
        }
        .into());
    }
    let json_bytes =
        ByteLength::new(u64::try_from(text.len()).map_err(|_| FormatReadError::AddressSpace)?);
    limits.check_manifest(json_bytes, &[])?;
    preflight::check(text, limits.json.depth)?;
    Ok(strict_read(text)?)
}

/// Bounded dispatch precedes format-specific member or document validation.
/// Recognizing V1 supplies no conversion or publication authority.
pub fn dispatch_envelope(
    text: &str,
    limits: FormatReadLimits,
) -> Result<EnvelopeKind, FormatError> {
    let fields = bounded_fields(text, limits)?;
    if fields.contains_key("format") && fields.contains_key("file_type") {
        return Err(FormatError::InvalidDispatch);
    }
    let version = fields.get("version").ok_or(FormatError::InvalidDispatch)?;
    if let Some(tag) = fields.get("format") {
        let format: String = strict_read(tag.get())?;
        let unsupported = || FormatError::Unsupported {
            format: format.clone(),
            version: version.get().into(),
        };
        if format != FORMAT {
            return Err(unsupported());
        }
        let number: u64 = strict_read(version.get()).map_err(|_| unsupported())?;
        if format == FORMAT && number == VERSION {
            return Ok(EnvelopeKind::NativeV3);
        }
        return Err(FormatError::Unsupported {
            format,
            version: version.get().into(),
        });
    }
    if let Some(tag) = fields.get("file_type") {
        let format: String = strict_read(tag.get())?;
        let value: String = strict_read(version.get()).map_err(|_| FormatError::Unsupported {
            format: format.clone(),
            version: version.get().into(),
        })?;
        if format == "project" {
            match value.as_str() {
                "1.0" => return Ok(EnvelopeKind::LegacyProject(LegacyProjectVersion::V1_0)),
                "1.1" => return Ok(EnvelopeKind::LegacyProject(LegacyProjectVersion::V1_1)),
                _ => {}
            }
        }
        return Err(FormatError::Unsupported {
            format,
            version: version.get().into(),
        });
    }
    Err(FormatError::InvalidDispatch)
}

/// Decoded but unpublished input; validation requires its complete immutable asset closure.
#[must_use]
pub struct DecodedEnvelope {
    publication: PublicationId,
    candidate: ProjectCandidate,
    assets: Vec<AssetRecord>,
    limits: FormatReadLimits,
}
impl DecodedEnvelope {
    /// Retained file metadata; never part of the authored document.
    pub const fn publication(&self) -> PublicationId {
        self.publication
    }
    /// Inspect only after strict envelope dispatch; this does not open a document.
    pub fn decode(text: &str, limits: FormatReadLimits) -> Result<Self, FormatError> {
        if let EnvelopeKind::LegacyProject(version) = dispatch_envelope(text, limits)? {
            return Err(FormatError::RequiresConversion(version));
        }
        let envelope: BorrowedEnvelope<'_> = strict_read(text)?;
        // Dispatch has validated these fields; strict root decoding also rejects additions.
        let BorrowedEnvelope {
            document,
            assets,
            publication,
            ..
        } = envelope;
        let json_bytes =
            ByteLength::new(u64::try_from(text.len()).map_err(|_| FormatReadError::AddressSpace)?);
        let assets = manifest::decode(assets.get(), json_bytes, limits)?;
        let mut decoder = serde_json::Deserializer::from_str(document.get());
        let candidate = ProjectCandidate::deserialize(Strict(&mut decoder))?;
        decoder.end()?;
        Ok(Self {
            publication,
            candidate,
            assets,
            limits,
        })
    }

    pub fn asset_records(&self) -> &[AssetRecord] {
        &self.assets
    }

    pub fn validate(self, assets: &CanonicalAssets) -> Result<ProjectDocument, FormatError> {
        let referenced: BTreeSet<_> = self
            .candidate
            .sampling
            .asset_references()
            .map(|(id, _)| id)
            .collect();
        let declared: BTreeSet<_> = self.assets.iter().map(|record| record.id).collect();
        let supplied: BTreeSet<_> = assets
            .iter()
            .map(crate::assets::CanonicalAsset::id)
            .collect();
        check_asset_closure(
            &referenced,
            &declared,
            AssetClosureMismatch::UndeclaredReference,
            AssetClosureMismatch::UnreferencedDeclaration,
        )?;
        check_asset_closure(
            &declared,
            &supplied,
            AssetClosureMismatch::MissingPayload,
            AssetClosureMismatch::UndeclaredPayload,
        )?;
        validate_asset_records(&self.assets, assets, self.limits)?;
        self.candidate
            .validate(assets)
            .map_err(|error| FormatError::Document(Box::new(error)))
    }
}

fn check_asset_closure(
    expected: &BTreeSet<AssetId>,
    actual: &BTreeSet<AssetId>,
    missing: AssetClosureMismatch,
    unexpected: AssetClosureMismatch,
) -> Result<(), FormatError> {
    let mismatch = expected
        .difference(actual)
        .next()
        .map(|asset| (*asset, missing))
        .or_else(|| {
            actual
                .difference(expected)
                .next()
                .map(|asset| (*asset, unexpected))
        });
    if let Some((asset, mismatch)) = mismatch {
        return Err(FormatError::AssetClosure { asset, mismatch });
    }
    Ok(())
}

fn validate_asset_records(
    records: &[AssetRecord],
    assets: &CanonicalAssets,
    limits: FormatReadLimits,
) -> Result<(), FormatError> {
    for record in records {
        let asset = assets
            .get(record.id, record.encoding)
            .map_err(|_| FormatError::AssetContent(record.id))?;
        limits.check_asset(asset).map_err(|source| AssetReadError {
            asset: record.id(),
            source,
        })?;
        if asset
            .payload_bytes()
            .map_err(|_| FormatError::AssetContent(record.id))?
            .as_u64()
            != record.byte_length.get()
        {
            return Err(FormatError::AssetContent(record.id));
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct WrittenEnvelope<'a> {
    format: &'static str,
    version: u64,
    publication: PublicationId,
    document: &'a ProjectDocument,
    assets: &'a [AssetRecord],
}

fn asset_records(
    assets: &CanonicalAssets,
    limits: FormatReadLimits,
) -> Result<Vec<AssetRecord>, FormatError> {
    let mut records = Vec::new();
    for asset in assets.iter() {
        limits.check_asset(asset).map_err(|source| AssetReadError {
            asset: asset.id(),
            source,
        })?;
        records.push(AssetRecord {
            id: asset.id(),
            path: CanonicalAssetPath::for_asset(asset.id(), asset.encoding()),
            byte_length: ByteLength::new(
                asset
                    .payload_bytes()
                    .map_err(|_| FormatError::AssetContent(asset.id()))?
                    .as_u64(),
            ),
            encoding: asset.encoding(),
        });
    }
    records.sort_by_key(|record| record.id);
    Ok(records)
}

/// Encode the strict JSON member, requiring exactly the referenced asset closure.
pub fn encode_envelope(
    document: &ProjectDocument,
    assets: &CanonicalAssets,
    publication: PublicationId,
    limits: FormatReadLimits,
) -> Result<String, FormatError> {
    let referenced: BTreeSet<_> = document
        .data()
        .sampling
        .asset_references()
        .map(|(id, _)| id)
        .collect();
    let supplied: BTreeSet<_> = assets
        .iter()
        .map(crate::assets::CanonicalAsset::id)
        .collect();
    check_asset_closure(
        &referenced,
        &supplied,
        AssetClosureMismatch::MissingReferencedPayload,
        AssetClosureMismatch::UnreferencedPayload,
    )?;
    let _validated = document
        .candidate()
        .validate(assets)
        .map_err(|error| FormatError::Document(Box::new(error)))?;
    let records = asset_records(assets, limits)?;
    // Serialize typed fields directly: their order is fixed and authored maps
    // are BTreeMaps. A Value intermediate can widen f32 and make numeric text
    // depend on serde_json's arbitrary_precision feature.
    let encoded = serde_json::to_string(&WrittenEnvelope {
        format: FORMAT,
        version: VERSION,
        publication,
        document,
        assets: &records,
    })?;
    let _kind = dispatch_envelope(&encoded, limits)?;
    limits.check_manifest(
        ByteLength::new(u64::try_from(encoded.len()).map_err(|_| FormatReadError::AddressSpace)?),
        &records,
    )?;
    Ok(encoded)
}

/// Authored content identity, including editor metadata and source asset IDs.
/// Runtime subscriptions, render rate and prepared caches are outside this document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct SemanticProjectDigest([u8; 32]);
impl SemanticProjectDigest {
    pub fn of(document: &ProjectDocument) -> Result<Self, FormatError> {
        // Hash the same direct JSON serialization without retaining a document-sized
        // byte buffer. This writer performs no external I/O.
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
        let mut writer = HashWriter(Sha256::new());
        serde_json::to_writer(&mut writer, document)?;
        Ok(Self(writer.0.finalize().into()))
    }
    pub const fn bytes(self) -> [u8; 32] {
        self.0
    }
}
