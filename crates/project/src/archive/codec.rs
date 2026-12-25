use super::{ArchiveError, ArchiveLimits, directory, member};
use crate::{
    assets::CanonicalAssets,
    document::ProjectDocument,
    format::{
        ByteLength, DecodedEnvelope, EnvelopeKind, FormatReadBudget, LegacyProjectVersion,
        PublicationId, dispatch_envelope, encode_envelope,
    },
};
use std::io::{Read, Seek, SeekFrom, Write};
use zip::{CompressionMethod, DateTime, write::SimpleFileOptions};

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
    write_members(
        writer,
        "project.json",
        &json,
        assets,
        envelope.asset_records(),
        limits,
    )
}

/// Write a standalone preset or template with its exact embedded asset closure.
pub fn encode_package<W: Write + Seek>(
    writer: &mut W,
    package: &crate::format::package::ValidatedPackage,
    limits: ArchiveLimits,
) -> Result<(), ArchiveError> {
    let json = package.encode(limits.format)?;
    let envelope = crate::format::package::DecodedPackage::decode(&json, limits.format)?;
    write_members(
        writer,
        "package.json",
        &json,
        package.assets(),
        envelope.asset_records(),
        limits,
    )
}

fn write_members<W: Write + Seek>(
    writer: &mut W,
    member_name: &str,
    json: &str,
    assets: &CanonicalAssets,
    records: &[crate::format::AssetRecord],
    limits: ArchiveLimits,
) -> Result<(), ArchiveError> {
    let mut archive = zip::ZipWriter::new(writer);
    for record in records {
        let asset = assets.get(record.id(), record.encoding())?;
        archive.start_file(record.path().as_str(), options())?;
        archive.write_all(asset.bytes())?;
    }
    archive.start_file(member_name, options())?;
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

/// Inspect only a ZIP's bounded project member before a V1 writer replaces it.
/// This identifies the format without granting authority to open the document.
pub fn inspect_project_kind<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<EnvelopeKind, ArchiveError> {
    let directory = directory::read(reader, limits)?;
    let mut budget = FormatReadBudget::new(limits.format);
    let json = read_document(reader, &directory, "project.json", &mut budget)?;
    Ok(dispatch_envelope(&json, limits.format)?)
}

fn read_document<R: Read + Seek>(
    reader: &mut R,
    directory: &directory::Directory,
    member_name: &'static str,
    budget: &mut FormatReadBudget,
) -> Result<String, ArchiveError> {
    let project = directory.document(member_name)?;
    member::decode(reader, project, |input| {
        budget
            .read_json(input, project.decoded)
            .map_err(ArchiveError::from)
    })
}

/// Decode bounded native content or dispatch a legacy source for conversion.
/// Legacy dispatch does not validate the legacy project or convert its assets.
pub fn decode<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<DecodedArchive, ArchiveError> {
    let length = reader.seek(SeekFrom::End(0))?;
    if length > limits.input_bytes.get() {
        return Err(ArchiveError::InputLimit);
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut prefix = [0_u8; 4];
    if length >= 4 {
        reader.read_exact(&mut prefix)?;
    }
    reader.seek(SeekFrom::Start(0))?;
    let mut budget = FormatReadBudget::new(limits.format);
    if length < 4 || prefix.get(..2) != Some(b"PK") {
        let json = budget.read_json(reader, ByteLength::new(length))?;
        return legacy_dispatch(json, limits);
    }
    let mut directory = directory::read(reader, limits)?;
    let json = read_document(reader, &directory, "project.json", &mut budget)?;
    if let EnvelopeKind::LegacyProject(version) = dispatch_envelope(&json, limits.format)? {
        return Ok(DecodedArchive::Legacy {
            version,
            project_json: json,
        });
    }
    directory.validate_native(reader)?;
    let envelope = DecodedEnvelope::decode(&json, limits.format)?;
    let assets = read_assets(
        reader,
        &mut directory,
        "project.json",
        envelope.asset_records(),
        &mut budget,
    )?;
    let publication = envelope.publication();
    let document = envelope.validate(&assets)?;
    Ok(DecodedArchive::Native {
        publication,
        document: Box::new(document),
        assets,
    })
}

/// Read a standalone package without admitting it as a project or V1 source.
pub fn decode_package<R: Read + Seek>(
    reader: &mut R,
    limits: ArchiveLimits,
) -> Result<crate::format::package::ValidatedPackage, ArchiveError> {
    let mut directory = directory::read(reader, limits)?;
    directory.validate_native(reader)?;
    let mut budget = FormatReadBudget::new(limits.format);
    let json = read_document(reader, &directory, "package.json", &mut budget)?;
    let package = crate::format::package::DecodedPackage::decode(&json, limits.format)?;
    let assets = read_assets(
        reader,
        &mut directory,
        "package.json",
        package.asset_records(),
        &mut budget,
    )?;
    Ok(package.validate(assets)?)
}

fn read_assets<R: Read + Seek>(
    reader: &mut R,
    directory: &mut directory::Directory,
    member_name: &str,
    records: &[crate::format::AssetRecord],
    budget: &mut FormatReadBudget,
) -> Result<CanonicalAssets, ArchiveError> {
    // Physical layout validation requires local-offset order. Only afterwards
    // reuse this existing allocation as the canonical name lookup index.
    directory
        .entries
        .sort_unstable_by(|a, b| a.name.cmp(&b.name));
    for record in records {
        if directory
            .entries
            .binary_search_by(|entry| entry.name.as_slice().cmp(record.path().as_str().as_bytes()))
            .is_err()
        {
            return Err(ArchiveError::Missing(record.path().as_str().into()));
        }
    }
    for entry in &directory.entries {
        // Admitted records are ordered by digest, which also orders their
        // canonical assets/<digest>.<encoding> paths; IDs cannot repeat.
        if entry.name != member_name.as_bytes()
            && records
                .binary_search_by(|record| {
                    record.path().as_str().as_bytes().cmp(entry.name.as_slice())
                })
                .is_err()
        {
            return Err(ArchiveError::Member(
                String::from_utf8_lossy(&entry.name).into_owned(),
            ));
        }
    }
    let mut assets = CanonicalAssets::default();
    for record in records {
        let index = directory
            .entries
            .binary_search_by(|entry| entry.name.as_slice().cmp(record.path().as_str().as_bytes()))
            .ok()
            .ok_or_else(|| ArchiveError::Missing(record.path().as_str().into()))?;
        let entry = &directory.entries[index];
        if entry.decoded != record.byte_length() {
            return Err(ArchiveError::Member(record.path().as_str().into()));
        }
        let asset = member::decode(reader, entry, |input| {
            budget.read_asset(input, record).map_err(ArchiveError::from)
        })?;
        let id = assets.insert(asset)?;
        if id != record.id() {
            return Err(ArchiveError::Member(record.path().as_str().into()));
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
