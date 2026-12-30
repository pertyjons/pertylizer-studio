use perty_core::units::DeviceSampleRate;
use perty_project::assets::{
    AssetEncoding, AssetError, AssetId, CanonicalAsset, CanonicalAssets, PcmShape,
    SourceChannelCount, SourceFrameCount, SourceSampleRate,
};

fn shape(rate: u32, channels: u32, frames: u64) -> PcmShape {
    PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(rate).unwrap()).unwrap(),
        SourceChannelCount::try_from(channels).unwrap(),
        SourceFrameCount::try_from(frames).unwrap(),
    )
}

fn golden() -> CanonicalAsset {
    CanonicalAsset::from_pcm(shape(48000, 2, 2), &[0.0, -0.0, 0.25, -0.25]).unwrap()
}

#[test]
fn pcm_header_digest_and_signed_zero_match_an_independent_byte_fixture() {
    // Fixed fixture cross-checked with Python struct.pack('<IIQ') / '<ffff'
    // and hashlib.sha256, independently of the Rust encoder.
    let expected = b"PTYPCM2\0\x80\xbb\0\0\x02\0\0\0\x02\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x80\0\0\x80\x3e\0\0\x80\xbe";
    let asset = golden();
    assert_eq!(asset.bytes(), expected);
    assert_eq!(
        asset.id().to_string(),
        "sha256:ee3e55232d513c74dae7276017c5b9b790d37207d3aa22d4438ddc2c4a7c4488"
    );
    assert_eq!(asset.pcm_shape(), Some(shape(48000, 2, 2)));
    let restored = CanonicalAsset::from_claimed_bytes(
        asset.id(),
        asset.encoding(),
        expected.to_vec().into_boxed_slice(),
    )
    .unwrap();
    assert_eq!(restored.id(), asset.id());
    assert_eq!(restored.bytes(), asset.bytes());
    let positive_zero =
        CanonicalAsset::from_pcm(shape(48000, 2, 2), &[0.0, 0.0, 0.25, -0.25]).unwrap();
    assert_ne!(positive_zero.id(), asset.id());
}

#[test]
fn asset_id_encoding_is_exact_and_independent_of_file_names() {
    let empty = CanonicalAsset::from_bytes(AssetEncoding::SourceBytesV1, Box::default()).unwrap();
    assert_eq!(
        empty.id().to_string(),
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let text = empty.id().to_string();
    assert_eq!(text.parse::<AssetId>().unwrap(), empty.id());
    let json = serde_json::to_string(&empty.id()).unwrap();
    assert_eq!(serde_json::from_str::<AssetId>(&json).unwrap(), empty.id());
    for invalid in [
        text.to_uppercase(),
        text[1..].into(),
        format!("{text}0"),
        text.replace("sha256:", ""),
        "sha256:0".into(),
    ] {
        assert!(matches!(
            invalid.parse::<AssetId>(),
            Err(AssetError::InvalidId)
        ));
    }
    for invalid in ["1", "null", "true", r#""sha256:ABC""#] {
        assert!(serde_json::from_str::<AssetId>(invalid).is_err());
    }
    assert!(serde_json::from_str::<AssetEncoding>(r#""wav""#).is_err());
}

#[test]
fn malformed_pcm_headers_lengths_and_nonfinite_values_refuse() {
    let bytes = golden().bytes().to_vec();
    for end in [0, 7, 8, 23] {
        assert!(matches!(
            CanonicalAsset::from_bytes(
                AssetEncoding::PcmF32LeV1,
                bytes[..end].to_vec().into_boxed_slice()
            ),
            Err(AssetError::InvalidHeader)
        ));
    }
    let mut wrong_magic = bytes.clone();
    wrong_magic[0] = b'X';
    assert!(matches!(
        CanonicalAsset::from_bytes(AssetEncoding::PcmF32LeV1, wrong_magic.into_boxed_slice()),
        Err(AssetError::InvalidHeader)
    ));
    for (start, end) in [(8, 12), (12, 16), (16, 24)] {
        let mut zero = bytes.clone();
        zero[start..end].fill(0);
        assert!(matches!(
            CanonicalAsset::from_bytes(AssetEncoding::PcmF32LeV1, zero.into_boxed_slice()),
            Err(AssetError::EmptyShape)
        ));
    }
    let mut overflowing = bytes.clone();
    overflowing[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(matches!(
        CanonicalAsset::from_bytes(AssetEncoding::PcmF32LeV1, overflowing.into_boxed_slice()),
        Err(AssetError::LengthOverflow)
    ));
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(matches!(
        CanonicalAsset::from_bytes(AssetEncoding::PcmF32LeV1, trailing.into_boxed_slice()),
        Err(AssetError::LengthMismatch { .. })
    ));
    assert!(matches!(
        CanonicalAsset::from_bytes(
            AssetEncoding::PcmF32LeV1,
            bytes[..39].to_vec().into_boxed_slice()
        ),
        Err(AssetError::LengthMismatch { .. })
    ));
    for sample in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut nonfinite = bytes.clone();
        nonfinite[28..32].copy_from_slice(&sample.to_le_bytes());
        assert!(matches!(
            CanonicalAsset::from_bytes(AssetEncoding::PcmF32LeV1, nonfinite.into_boxed_slice()),
            Err(AssetError::NonFinitePcm { index: 1 })
        ));
        assert!(matches!(
            CanonicalAsset::from_pcm(shape(48000, 1, 1), &[sample]),
            Err(AssetError::NonFinitePcm { index: 0 })
        ));
    }
}

#[test]
fn shape_checks_are_source_units_without_silent_renderer_clamping() {
    assert!(DeviceSampleRate::new(0).is_err());
    assert!(SourceChannelCount::try_from(0).is_err());
    assert!(SourceFrameCount::try_from(0).is_err());
    let asset = CanonicalAsset::from_pcm(shape(768000, 3, 1), &[0.0, 0.25, -0.25]).unwrap();
    assert_eq!(asset.pcm_shape(), Some(shape(768000, 3, 1)));
    assert!(matches!(
        CanonicalAsset::from_pcm(shape(48000, 2, 2), &[0.0; 3]),
        Err(AssetError::LengthMismatch { .. })
    ));
    assert!(matches!(
        CanonicalAsset::from_pcm(shape(48000, 2, u64::MAX), &[]),
        Err(AssetError::LengthOverflow)
    ));
}

#[test]
fn store_deduplicates_only_equal_bytes_and_rejects_encoding_conflicts_atomically() {
    let mut store = CanonicalAssets::default();
    let pcm = golden();
    let id = pcm.id();
    let bytes = pcm.bytes().to_vec();
    assert_eq!(store.insert(pcm).unwrap(), id);
    assert_eq!(store.insert(golden()).unwrap(), id);
    assert_eq!(store.iter().count(), 1);
    let conflicting = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        bytes.clone().into_boxed_slice(),
    )
    .unwrap();
    assert!(matches!(
        store.insert(conflicting),
        Err(AssetError::EncodingMismatch { .. })
    ));
    assert_eq!(store.iter().count(), 1);
    assert_eq!(
        store.get(id, AssetEncoding::PcmF32LeV1).unwrap().bytes(),
        bytes
    );
    assert!(matches!(
        store.get(id, AssetEncoding::SourceBytesV1),
        Err(AssetError::EncodingMismatch { .. })
    ));
    assert!(matches!(
        CanonicalAsset::from_claimed_bytes(
            id,
            AssetEncoding::SourceBytesV1,
            b"different".to_vec().into_boxed_slice()
        ),
        Err(AssetError::DigestMismatch(_))
    ));
    let snapshot = store.clone();
    let lease = store.lease(id, AssetEncoding::PcmF32LeV1).unwrap();
    assert!(matches!(
        store.lease(id, AssetEncoding::SourceBytesV1),
        Err(AssetError::EncodingMismatch { .. })
    ));
    store = CanonicalAssets::default();
    assert_eq!(store.iter().count(), 0);
    assert_eq!(
        snapshot.get(id, AssetEncoding::PcmF32LeV1).unwrap().bytes(),
        bytes
    );
    drop(snapshot);
    assert_eq!(lease.asset().bytes(), bytes);
    assert_eq!(lease.asset().id(), id);
}

#[test]
fn batch_admission_publishes_no_prefix_when_a_later_asset_fails() {
    let mut store = CanonicalAssets::default();
    let id = store.insert(golden()).unwrap();
    let first = || {
        CanonicalAsset::from_bytes(
            AssetEncoding::SourceBytesV1,
            b"first candidate".to_vec().into_boxed_slice(),
        )
        .unwrap()
    };
    let first_id = first().id();
    let conflict = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        golden().bytes().to_vec().into_boxed_slice(),
    )
    .unwrap();
    assert!(matches!(
        store.admit_batch([first(), conflict]),
        Err(AssetError::EncodingMismatch { .. })
    ));
    assert_eq!(store.iter().count(), 1);
    assert!(matches!(
        store.get(first_id, AssetEncoding::SourceBytesV1),
        Err(AssetError::Missing(_))
    ));
    let admitted = store.admit_batch([first(), golden()]).unwrap();
    assert_eq!(admitted.iter().count(), 2);
    assert_eq!(store.iter().count(), 1);
    assert_eq!(
        admitted.get(id, AssetEncoding::PcmF32LeV1).unwrap().bytes(),
        golden().bytes()
    );
    assert_eq!(
        admitted
            .get(first_id, AssetEncoding::SourceBytesV1)
            .unwrap()
            .bytes(),
        b"first candidate"
    );
}

#[test]
fn asset_debug_reports_metadata_without_dumping_audio_or_source_bytes() {
    let asset = CanonicalAsset::from_bytes(
        AssetEncoding::SourceBytesV1,
        vec![b'X'; 65536].into_boxed_slice(),
    )
    .unwrap();
    let description = format!("{asset:?}");
    assert!(description.len() < 256);
    assert!(!description.contains("XXXX"));
    let mut store = CanonicalAssets::default();
    let _id = store.insert(asset).unwrap();
    assert!(format!("{store:?}").len() < 100);
}
