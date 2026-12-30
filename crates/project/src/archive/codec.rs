use super::{ArchiveError, ArchiveLimits};
use crate::{
    assets::CanonicalAssets,
    document::ProjectDocument,
    format::{
        ByteLength, DecodedEnvelope, EnvelopeKind, FormatReadBudget, LegacyProjectVersion,
        PublicationId, dispatch_envelope, encode_envelope,
    },
};
use std::{
    collections::HashSet,
    io::{Read, Seek, SeekFrom, Write},
};
use zip::{CompressionMethod, DateTime, ZipArchive, result::ZipError, write::SimpleFileOptions};

/// The archive member that holds the project.
const DOCUMENT: &str = "project.json";

/// Validated native content or legacy source awaiting explicit conversion.
/// Decoding alone does not grant application publication or saved-file authority.
pub enum DecodedArchive {
    Native {
        publication: PublicationId,
        document: Box<ProjectDocument>,
        assets: CanonicalAssets,
    },
    /// Only dispatch: the caller still owns the original immutable container.
    Legacy {
        version: LegacyProjectVersion,
        project_json: String,
    },
}

/// Encode a native document into a fresh, empty seekable output.
/// The caller owns atomic publication and must discard partial output on error.
pub fn encode<W: Write + Seek>(
    writer: &mut W,
    document: &ProjectDocument,
    assets: &CanonicalAssets,
    publication: PublicationId,
    limits: ArchiveLimits,
) -> Result<(), ArchiveError> {
    let json = encode_envelope(document, assets, publication, limits.format)?;
    let envelope = DecodedEnvelope::decode(&json, limits.format)?;
    let mut archive = zip::ZipWriter::new(writer);
    for record in envelope.asset_records() {
        let asset = assets.get(record.id(), record.encoding())?;
        archive.start_file(record.path().as_str(), options())?;
        archive.write_all(asset.bytes())?;
    }
    archive.start_file(DOCUMENT, options())?;
    archive.write_all(json.as_bytes())?;
    let writer = archive.finish()?;
    if writer.seek(SeekFrom::End(0))? > limits.input_bytes.get() {
        return Err(ArchiveError::InputLimit);
    }
    Ok(())
}

fn options() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .unix_permissions(0)
        // Compressed data can exceed its source length near the ZIP32 limit.
        .large_file(true)
}

/// The publication of a native project, read without its audio.
pub fn read_publication<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<PublicationId, ArchiveError> {
    let _checked = input_length(reader, limits)?;
    let mut archive = open(reader, limits)?;
    archive.validate_header_consistency()?;
    let mut budget = FormatReadBudget::new(limits.format);
    let json = read_document(&mut archive, &mut budget)?;
    Ok(DecodedEnvelope::decode(&json, limits.format)?.publication())
}

fn input_length<R: Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<ByteLength, ArchiveError> {
    let length = ByteLength::new(reader.seek(SeekFrom::End(0))?);
    if length > limits.input_bytes {
        return Err(ArchiveError::InputLimit);
    }
    reader.seek(SeekFrom::Start(0))?;
    Ok(length)
}

fn open<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<ZipArchive<&mut R>, ArchiveError> {
    let archive = ZipArchive::new(reader)?;
    if archive.len() > limits.format.entries.get() {
        return Err(ArchiveError::EntryLimit);
    }
    Ok(archive)
}

fn read_document<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    budget: &mut FormatReadBudget,
) -> Result<String, ArchiveError> {
    let member = archive.by_name(DOCUMENT).map_err(|error| match error {
        ZipError::FileNotFound => ArchiveError::Missing(DOCUMENT.into()),
        error => error.into(),
    })?;
    let length = ByteLength::new(member.size());
    Ok(budget.read_json(member, length)?)
}

/// Decode bounded native content or dispatch a legacy source for conversion.
/// Legacy dispatch does not validate the legacy project or convert its assets.
pub fn decode<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<DecodedArchive, ArchiveError> {
    let length = input_length(reader, limits)?;
    let mut prefix = [0_u8; 4];
    if length.get() >= 4 {
        reader.read_exact(&mut prefix)?;
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut budget = FormatReadBudget::new(limits.format);
    if length.get() < 4 || prefix.get(..2) != Some(b"PK") {
        let json = budget.read_json(reader, length)?;
        return legacy_dispatch(json, limits);
    }
    let mut archive = open(reader, limits)?;
    let json = read_document(&mut archive, &mut budget)?;
    if let EnvelopeKind::LegacyProject(version) = dispatch_envelope(&json, limits.format)? {
        return Ok(DecodedArchive::Legacy {
            version,
            project_json: json,
        });
    }
    // Repeated names, overlapping members and members the directory leaves out.
    archive.validate_header_consistency()?;
    let envelope = DecodedEnvelope::decode(&json, limits.format)?;
    let assets = read_assets(&mut archive, envelope.asset_records(), &mut budget)?;
    let publication = envelope.publication();
    let document = envelope.validate(&assets)?;
    Ok(DecodedArchive::Native {
        publication,
        document: Box::new(document),
        assets,
    })
}

fn read_assets<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    records: &[crate::format::AssetRecord],
    budget: &mut FormatReadBudget,
) -> Result<CanonicalAssets, ArchiveError> {
    // Name every member that is missing or not declared before decoding audio.
    for record in records {
        if archive.index_for_name(record.path().as_str()).is_none() {
            return Err(ArchiveError::Missing(record.path().as_str().into()));
        }
    }
    let declared: HashSet<_> = records
        .iter()
        .map(|record| record.path().as_str())
        .collect();
    for name in archive.file_names() {
        let name = name?;
        if name != DOCUMENT && !declared.contains(name.as_ref()) {
            return Err(ArchiveError::Member(name.into_owned()));
        }
    }
    let mut assets = CanonicalAssets::default();
    for record in records {
        let path = record.path().as_str();
        let member = archive.by_name(path)?;
        let asset = budget.read_asset(member, record)?;
        if assets.insert(asset)? != record.id() {
            return Err(ArchiveError::Member(path.into()));
        }
    }
    Ok(assets)
}

fn legacy_dispatch(json: String, limits: ArchiveLimits) -> Result<DecodedArchive, ArchiveError> {
    match dispatch_envelope(&json, limits.format)? {
        EnvelopeKind::LegacyProject(version) => Ok(DecodedArchive::Legacy {
            version,
            project_json: json,
        }),
        EnvelopeKind::NativeV3 => Err(ArchiveError::Structure(
            "native projects require a ZIP container",
        )),
    }
}
