#[path = "support/note_rack_fixture.rs"]
mod canonical_fixture;
#[path = "support/sample_map_fixture.rs"]
mod sample_map_fixture;

use perty_project::{
    assets::{AssetError, CanonicalAsset, CanonicalAssets},
    format::{
        ArchiveEntryLimit, AssetReadError, ByteLength, DecodedEnvelope, FormatError,
        FormatReadBudget, FormatReadError, FormatReadLimits, PcmChannelLimit, PcmSampleRateLimit,
        ReadLimitKind, encode_envelope,
    },
};
use std::{
    cell::Cell,
    io::{self, Read},
};

struct Counted<'a> {
    bytes: &'a [u8],
    consumed: &'a Cell<usize>,
    chunk: usize,
    interrupt: bool,
}
impl Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.interrupt {
            self.interrupt = false;
            return Err(io::ErrorKind::Interrupted.into());
        }
        let count = buffer.len().min(self.bytes.len()).min(self.chunk);
        buffer[..count].copy_from_slice(&self.bytes[..count]);
        self.bytes = &self.bytes[count..];
        self.consumed.set(self.consumed.get() + count);
        Ok(count)
    }
}
fn counted<'a>(bytes: &'a [u8], consumed: &'a Cell<usize>) -> Counted<'a> {
    Counted {
        bytes,
        consumed,
        chunk: 3,
        interrupt: true,
    }
}
fn fixture() -> (String, CanonicalAssets) {
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    (
        encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            FormatReadLimits::DEFAULT,
        )
        .unwrap(),
        assets,
    )
}
fn length(text: &str) -> ByteLength {
    ByteLength::new(u64::try_from(text.len()).unwrap())
}

fn read_asset(
    budget: &mut FormatReadBudget,
    reader: impl Read,
    record: &perty_project::format::AssetRecord,
) -> Result<CanonicalAsset, FormatReadError> {
    budget.read_asset(reader, record).map_err(|failure| {
        assert_eq!(failure.asset, record.id());
        assert!(failure.to_string().contains(&record.id().to_string()));
        failure.source
    })
}

#[test]
fn default_profile_matches_format_admission_contract() {
    let limits = FormatReadLimits::default();
    assert_eq!(limits.entries.get(), 100_000);
    assert_eq!(limits.json.bytes.get(), 64 * 1024 * 1024);
    assert_eq!(limits.json.depth.get(), 128);
    assert_eq!(limits.asset_bytes.get(), 8 * 1024 * 1024 * 1024);
    assert_eq!(limits.total_decoded_bytes.get(), 32 * 1024 * 1024 * 1024);
    assert_eq!(limits.pcm_channels.get(), 64);
    assert_eq!(limits.pcm_sample_rate.get(), 768_000);
}

#[test]
fn fragmented_interrupted_members_load_one_complete_exact_package() {
    let (json, originals) = fixture();
    let limits = FormatReadLimits::DEFAULT;
    let mut budget = FormatReadBudget::new(limits);
    let consumed = Cell::new(0);
    let text = budget
        .read_json(counted(json.as_bytes(), &consumed), length(&json))
        .unwrap();
    assert_eq!(consumed.get(), json.len());
    let envelope = DecodedEnvelope::decode(&text, limits).unwrap();
    let mut loaded = CanonicalAssets::default();
    for record in envelope.asset_records() {
        let original = originals.get(record.id(), record.encoding()).unwrap();
        consumed.set(0);
        let asset = read_asset(&mut budget, counted(original.bytes(), &consumed), record).unwrap();
        assert_eq!(asset.bytes(), original.bytes());
        assert_eq!(asset.id(), record.id());
        assert_eq!(consumed.get(), original.bytes().len());
        assert_eq!(loaded.insert(asset).unwrap(), record.id());
    }
    let document = envelope.validate(&loaded).unwrap();
    let expected = DecodedEnvelope::decode(&json, limits)
        .unwrap()
        .validate(&originals)
        .unwrap();
    assert_eq!(document, expected);
}

#[test]
fn inert_source_bytes_round_trip_empty_and_irregular_buffer_growth() {
    use perty_project::{
        assets::AssetEncoding,
        sampling::{SampleAsset, SampleSource, SamplingData},
    };
    for size in [0, 60_001] {
        let (mut candidate, mut assets) = sample_map_fixture::fixture();
        let original = CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            vec![0xa5; size].into_boxed_slice(),
        )
        .unwrap();
        let original_id = assets.insert(original).unwrap();
        let sample = &candidate.sampling.samples()[0];
        let sample = SampleAsset::new(
            sample.id(),
            sample.name().into(),
            sample.description().into(),
            sample.pcm(),
            sample.defaults(),
            SampleSource::new(sample.source().origin().clone(), Some(original_id)),
        );
        candidate.sampling =
            SamplingData::new(vec![sample], candidate.sampling.maps().to_vec()).unwrap();
        let document = candidate.validate(&assets).unwrap();
        let limits = FormatReadLimits::DEFAULT;
        let json = encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            limits,
        )
        .unwrap();
        let mut budget = FormatReadBudget::new(limits);
        let text = budget.read_json(json.as_bytes(), length(&json)).unwrap();
        let envelope = DecodedEnvelope::decode(&text, limits).unwrap();
        let mut loaded = CanonicalAssets::default();
        for record in envelope.asset_records() {
            let original = assets.get(record.id(), record.encoding()).unwrap();
            let consumed = Cell::new(0);
            let asset =
                read_asset(&mut budget, counted(original.bytes(), &consumed), record).unwrap();
            assert_eq!(asset.bytes(), original.bytes());
            assert_eq!(consumed.get(), original.bytes().len());
            assert_eq!(loaded.insert(asset).unwrap(), record.id());
        }
        assert_eq!(envelope.validate(&loaded).unwrap(), document);
    }
}

#[test]
fn metadata_limits_refuse_without_reading_a_single_source_byte() {
    for kind in [
        ReadLimitKind::Entries,
        ReadLimitKind::JsonBytes,
        ReadLimitKind::TotalDecodedBytes,
    ] {
        let mut limits = FormatReadLimits::DEFAULT;
        match kind {
            ReadLimitKind::Entries => limits.entries = ArchiveEntryLimit::new(0),
            ReadLimitKind::JsonBytes => {
                limits.json.bytes = perty_project::json::CanonicalJsonBytes::new(1)
            }
            ReadLimitKind::TotalDecodedBytes => limits.total_decoded_bytes = ByteLength::new(1),
            _ => unreachable!(),
        }
        let consumed = Cell::new(0);
        let mut budget = FormatReadBudget::new(limits);
        assert!(
            matches!(budget.read_json(counted(b"{}", &consumed), ByteLength::new(2)), Err(FormatReadError::Limit(found)) if found == kind)
        );
        assert_eq!(consumed.get(), 0);
        assert!(matches!(
            budget.read_json(&b""[..], ByteLength::new(0)),
            Err(FormatReadError::Refused)
        ));
    }
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let record = &envelope.asset_records()[0];
    let asset = assets.get(record.id(), record.encoding()).unwrap();
    let limits = FormatReadLimits {
        asset_bytes: ByteLength::new(record.byte_length().get() - 1),
        ..FormatReadLimits::DEFAULT
    };
    let consumed = Cell::new(0);
    assert!(matches!(
        read_asset(
            &mut FormatReadBudget::new(limits),
            counted(asset.bytes(), &consumed),
            record
        ),
        Err(FormatReadError::Limit(ReadLimitKind::AssetBytes))
    ));
    assert_eq!(consumed.get(), 0);
}

#[test]
fn json_and_asset_members_share_entry_and_decoded_byte_budgets() {
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let record = &envelope.asset_records()[0];
    let asset = assets.get(record.id(), record.encoding()).unwrap();
    for kind in [ReadLimitKind::Entries, ReadLimitKind::TotalDecodedBytes] {
        let mut limits = FormatReadLimits::DEFAULT;
        match kind {
            ReadLimitKind::Entries => limits.entries = ArchiveEntryLimit::new(1),
            ReadLimitKind::TotalDecodedBytes => {
                limits.total_decoded_bytes =
                    ByteLength::new(length(&json).get() + record.byte_length().get() - 1)
            }
            _ => unreachable!(),
        }
        let mut budget = FormatReadBudget::new(limits);
        assert_eq!(
            budget.read_json(json.as_bytes(), length(&json)).unwrap(),
            json
        );
        let consumed = Cell::new(0);
        assert!(
            matches!(read_asset(&mut budget, counted(asset.bytes(), &consumed), record), Err(FormatReadError::Limit(found)) if found == kind)
        );
        assert_eq!(consumed.get(), 0);
    }
}

#[test]
fn false_member_lengths_short_streams_and_trailing_bytes_poison_the_operation() {
    for (bytes, declared) in [(&b"{}"[..], 3), (&b"{}more"[..], 2), (&b"x"[..], 0)] {
        let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
        let consumed = Cell::new(0);
        assert!(matches!(
            budget.read_json(counted(bytes, &consumed), ByteLength::new(declared)),
            Err(FormatReadError::MemberLength { .. })
        ));
        assert!(consumed.get() <= usize::try_from(declared).unwrap() + 1);
        assert!(matches!(
            budget.read_json(&b"{}"[..], ByteLength::new(2)),
            Err(FormatReadError::Refused)
        ));
    }
}

#[test]
fn invalid_pcm_shape_is_rejected_after_header_without_reading_payload() {
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let record = &envelope.asset_records()[0];
    let asset = assets.get(record.id(), record.encoding()).unwrap();
    for kind in [ReadLimitKind::PcmChannels, ReadLimitKind::PcmSampleRate] {
        let mut limits = FormatReadLimits::DEFAULT;
        match kind {
            ReadLimitKind::PcmChannels => limits.pcm_channels = PcmChannelLimit::new(0),
            ReadLimitKind::PcmSampleRate => {
                limits.pcm_sample_rate = PcmSampleRateLimit::new(44_099)
            }
            _ => unreachable!(),
        }
        let consumed = Cell::new(0);
        let mut budget = FormatReadBudget::new(limits);
        assert!(
            matches!(read_asset(&mut budget, counted(asset.bytes(), &consumed), record), Err(FormatReadError::Limit(found)) if found == kind)
        );
        assert_eq!(consumed.get(), 24);
        assert!(matches!(
            budget.read_json(&b""[..], ByteLength::new(0)),
            Err(FormatReadError::Refused)
        ));
    }
    for invalid in [0, 1, u64::MAX] {
        let mut bytes = asset.bytes().to_vec();
        bytes[16..24].copy_from_slice(&invalid.to_le_bytes());
        let consumed = Cell::new(0);
        assert!(
            read_asset(
                &mut FormatReadBudget::new(FormatReadLimits::DEFAULT),
                counted(&bytes, &consumed),
                record
            )
            .is_err()
        );
        assert_eq!(consumed.get(), 24);
    }
}

#[test]
fn corrupt_digest_nonfinite_pcm_and_trailing_asset_bytes_refuse() {
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let record = &envelope.asset_records()[0];
    let asset = assets.get(record.id(), record.encoding()).unwrap();
    let mut bytes = asset.bytes().to_vec();
    bytes[24..28].copy_from_slice(&0.0_f32.to_le_bytes());
    assert!(matches!(
        read_asset(
            &mut FormatReadBudget::new(FormatReadLimits::DEFAULT),
            bytes.as_slice(),
            record
        ),
        Err(FormatReadError::Asset(AssetError::DigestMismatch(_)))
    ));
    bytes[24..28].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(matches!(
        read_asset(
            &mut FormatReadBudget::new(FormatReadLimits::DEFAULT),
            bytes.as_slice(),
            record
        ),
        Err(FormatReadError::Asset(AssetError::NonFinitePcm { .. }))
    ));
    let mut bytes = asset.bytes().to_vec();
    bytes.push(0);
    assert!(matches!(
        read_asset(
            &mut FormatReadBudget::new(FormatReadLimits::DEFAULT),
            bytes.as_slice(),
            record
        ),
        Err(FormatReadError::MemberLength { .. })
    ));
}

#[test]
fn short_pcm_headers_and_payloads_are_named_length_refusals() {
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let record = &envelope.asset_records()[0];
    let asset = assets.get(record.id(), record.encoding()).unwrap();
    for size in [0, 23, 24, asset.bytes().len() - 1] {
        let consumed = Cell::new(0);
        let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
        assert!(matches!(
            read_asset(
                &mut budget,
                counted(&asset.bytes()[..size], &consumed),
                record
            ),
            Err(FormatReadError::MemberLength { .. })
        ));
        assert_eq!(consumed.get(), size);
        assert!(matches!(
            budget.read_json(&b"{}"[..], ByteLength::new(2)),
            Err(FormatReadError::Refused)
        ));
    }
}

#[test]
fn broken_read_counts_refuse_without_panicking_or_admitting_stale_bytes() {
    struct Oversized;
    impl Read for Oversized {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            Ok(buffer.len() + 1)
        }
    }
    let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
    assert!(matches!(
        budget.read_json(Oversized, ByteLength::new(2)),
        Err(FormatReadError::ReaderContract)
    ));
    assert!(matches!(
        budget.read_json(&b"{}"[..], ByteLength::new(2)),
        Err(FormatReadError::Refused)
    ));
    let (json, _) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
    assert!(matches!(
        read_asset(&mut budget, Oversized, &envelope.asset_records()[0]),
        Err(FormatReadError::ReaderContract)
    ));
    assert!(matches!(
        budget.read_json(&b"{}"[..], ByteLength::new(2)),
        Err(FormatReadError::Refused)
    ));
}

#[test]
fn manifest_and_owned_bank_limit_errors_keep_the_known_asset_identity() {
    let (json, assets) = fixture();
    let envelope = DecodedEnvelope::decode(&json, FormatReadLimits::DEFAULT).unwrap();
    let id = envelope.asset_records()[0].id();
    let limits = FormatReadLimits {
        asset_bytes: ByteLength::new(0),
        ..FormatReadLimits::DEFAULT
    };
    let result = DecodedEnvelope::decode(&json, limits);
    let Err(FormatError::AssetRead(failure)) = result else {
        panic!("expected named manifest refusal")
    };
    assert_eq!(failure.asset, id);
    assert!(failure.to_string().contains(&id.to_string()));
    let limits = FormatReadLimits {
        pcm_channels: PcmChannelLimit::new(0),
        ..FormatReadLimits::DEFAULT
    };
    let result = DecodedEnvelope::decode(&json, limits)
        .unwrap()
        .validate(&assets);
    let Err(FormatError::AssetRead(failure)) = result else {
        panic!("expected named bank refusal")
    };
    assert_eq!(failure.asset, id);
    assert!(failure.to_string().contains(&id.to_string()));
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let result = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        limits,
    );
    let Err(FormatError::AssetRead(failure)) = result else {
        panic!("expected named writer refusal")
    };
    assert_eq!(failure.asset, id);
    assert!(failure.to_string().contains(&id.to_string()));
}

#[test]
fn manifest_resource_limits_refuse_before_asset_read_or_document_publication() {
    let (json, _) = fixture();
    let original: serde_json::Value = serde_json::from_str(&json).unwrap();
    let limits = FormatReadLimits {
        entries: ArchiveEntryLimit::new(1),
        ..FormatReadLimits::DEFAULT
    };
    let mut input = original.clone();
    input["assets"] = serde_json::json!([null]);
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits),
        Err(FormatError::Read(FormatReadError::Limit(
            ReadLimitKind::Entries
        )))
    ));
    let limits = FormatReadLimits {
        asset_bytes: ByteLength::new(0),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        DecodedEnvelope::decode(&json, limits),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::Limit(ReadLimitKind::AssetBytes),
            ..
        }))
    ));
    let limits = FormatReadLimits {
        total_decoded_bytes: length(&json),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        DecodedEnvelope::decode(&json, limits),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::Limit(ReadLimitKind::TotalDecodedBytes),
            ..
        }))
    ));
    input = original;
    input["assets"][0]["byte_length"] =
        serde_json::json!(u64::try_from(usize::MAX / 2).unwrap() + 1);
    let limits = FormatReadLimits {
        asset_bytes: ByteLength::new(u64::MAX),
        total_decoded_bytes: ByteLength::new(u64::MAX),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::AddressSpace,
            ..
        }))
    ));
}

#[test]
fn impossible_contiguous_layout_is_refused_before_any_read_or_reservation() {
    let impossible = u64::try_from(usize::MAX / 2).unwrap() + 1;
    let mut limits = FormatReadLimits::DEFAULT;
    limits.json.bytes = perty_project::json::CanonicalJsonBytes::new(usize::MAX);
    limits.total_decoded_bytes = ByteLength::new(u64::MAX);
    let consumed = Cell::new(0);
    let mut budget = FormatReadBudget::new(limits);
    assert!(matches!(
        budget.read_json(counted(b"{}", &consumed), ByteLength::new(impossible)),
        Err(FormatReadError::AddressSpace)
    ));
    assert_eq!(consumed.get(), 0);
    assert!(matches!(
        budget.read_json(&b"{}"[..], ByteLength::new(2)),
        Err(FormatReadError::Refused)
    ));
}

#[cfg(target_pointer_width = "64")]
#[test]
fn manifest_aggregate_overflow_refuses_individually_addressable_declarations() {
    use perty_project::assets::AssetEncoding;
    let (json, _) = fixture();
    let mut input: serde_json::Value = serde_json::from_str(&json).unwrap();
    let other =
        CanonicalAsset::from_bytes(AssetEncoding::SourceBytesV1, vec![1].into_boxed_slice())
            .unwrap();
    let digest = other.id().to_string();
    let records = input["assets"].as_array_mut().unwrap();
    records.push(serde_json::json!({"id":other.id(),"path":format!("assets/{}.bin", &digest[7..]),"encoding":"source-bytes-v1","byte_length":0}));
    for record in records.iter_mut() {
        record["byte_length"] = serde_json::json!(u64::try_from(usize::MAX / 2).unwrap());
    }
    records.sort_by(|left, right| {
        left["id"]
            .as_str()
            .unwrap()
            .cmp(right["id"].as_str().unwrap())
    });
    let limits = FormatReadLimits {
        asset_bytes: ByteLength::new(u64::MAX),
        total_decoded_bytes: ByteLength::new(u64::MAX),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        DecodedEnvelope::decode(&input.to_string(), limits),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::SizeOverflow,
            ..
        }))
    ));
}

#[test]
fn writer_and_validation_cannot_bypass_the_read_profile() {
    let (candidate, assets) = sample_map_fixture::fixture();
    let document = candidate.validate(&assets).unwrap();
    let limits = FormatReadLimits {
        pcm_sample_rate: PcmSampleRateLimit::new(44_099),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            limits
        ),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::Limit(ReadLimitKind::PcmSampleRate),
            ..
        }))
    ));
    let json = encode_envelope(
        &document,
        &assets,
        perty_project::format::PublicationId::from([7; 32]),
        FormatReadLimits::DEFAULT,
    )
    .unwrap();
    assert!(matches!(
        DecodedEnvelope::decode(&json, limits)
            .unwrap()
            .validate(&assets),
        Err(FormatError::AssetRead(AssetReadError {
            source: FormatReadError::Limit(ReadLimitKind::PcmSampleRate),
            ..
        }))
    ));
    let limits = FormatReadLimits {
        entries: ArchiveEntryLimit::new(1),
        ..FormatReadLimits::DEFAULT
    };
    assert!(matches!(
        encode_envelope(
            &document,
            &assets,
            perty_project::format::PublicationId::from([7; 32]),
            limits
        ),
        Err(FormatError::Read(FormatReadError::Limit(
            ReadLimitKind::Entries
        )))
    ));
}

#[test]
fn io_and_utf8_failures_do_not_leave_a_reusable_partial_budget() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("injected read failure"))
        }
    }
    let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
    assert!(matches!(
        budget.read_json(Broken, ByteLength::new(2)),
        Err(FormatReadError::Io(_))
    ));
    assert!(matches!(
        budget.read_json(&b"{}"[..], ByteLength::new(2)),
        Err(FormatReadError::Refused)
    ));
    let mut budget = FormatReadBudget::new(FormatReadLimits::DEFAULT);
    assert!(matches!(
        budget.read_json(&b"\xff"[..], ByteLength::new(1)),
        Err(FormatReadError::Utf8(_))
    ));
    assert!(matches!(
        budget.read_json(&b"{}"[..], ByteLength::new(2)),
        Err(FormatReadError::Refused)
    ));
}
