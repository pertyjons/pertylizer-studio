use super::*;
use crate::sampling::SampleFrame;
#[test]
fn cache_hit_checks_equal_digest_bytes_and_rejects_a_forged_collision() {
    let shape = PcmShape::new(
        SourceSampleRate::try_from(DeviceSampleRate::new(4).unwrap()).unwrap(),
        SourceChannelCount::try_from(1).unwrap(),
        SourceFrameCount::try_from(2).unwrap(),
    );
    let source = CanonicalAsset::from_pcm(shape, &[0.25, 0.5])
        .unwrap()
        .into_lease();
    let region = SampleRegion::new(SampleFrame::new(0), SampleFrame::new(2)).unwrap();
    let profile =
        PcmPreparationProfile::linear_clamped_v1(DeviceSampleRate::new(8).unwrap()).unwrap();
    let limits = PcmPreparationLimits {
        storage: SnapshotStorageBytes::new(4096),
        work: PcmPreparationWork::new(100),
    };
    let prepared = prepare_derived_pcm(&source, region, profile, limits).unwrap();
    let equal = CanonicalAsset::from_pcm(shape, &[0.25, 0.5])
        .unwrap()
        .into_lease();
    assert!(prepared.can_reuse_for(&equal, region, profile).unwrap());
    let mut collision = CanonicalAsset::from_pcm(shape, &[0.25, -0.5]).unwrap();
    // Test-only forced digest collision: public constructors never permit
    // a claimed ID to disagree with bytes. Equality must still check bytes.
    collision.id = source.asset().id();
    assert!(matches!(
        prepared.can_reuse_for(&collision.into_lease(), region, profile),
        Err(PcmPreparationError::Asset(AssetError::DigestCollision(_)))
    ));
}
